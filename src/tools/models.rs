use super::command::{self, Action};
use super::{Item, Reading, Removal, ToolState, at, entries, if_present, visit_files};
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|path| !path.is_empty()).map(PathBuf::from)
}

/// Ollama's local models, including bytes that would survive removing any one model.
pub(crate) fn ollama(home: &Path) -> Reading {
    let root = env_path("OLLAMA_MODELS").unwrap_or_else(|| home.join(".ollama/models"));
    let program = command::find("ollama", home);
    read_ollama(&root, program.as_deref())
}

fn read_ollama(root: &Path, program: Option<&Path>) -> Reading {
    match if_present(fs::metadata(root), root) {
        Ok(Some(_)) => Reading::from_items(ollama_items(root, program)),
        Ok(None) if program.is_some() => Reading::from_items(Ok(Vec::new())),
        Ok(None) => Reading::state(ToolState::NotInstalled),
        Err(e) => Reading::state(ToolState::Failed(e)),
    }
}

fn ollama_items(root: &Path, program: Option<&Path>) -> Result<Vec<Item>, String> {
    let manifests = root.join("manifests");
    let db = Connection::open_in_memory().map_err(|e| format!("Could not open the Ollama manifest reader: {e}"))?;
    let mut references = HashMap::<String, (u64, usize)>::new();
    let mut models = BTreeMap::new();
    visit_files(&manifests, |path, _| {
        let relative = path.strip_prefix(&manifests).expect("the file is under manifests");
        let parts: Vec<_> = relative.components().filter_map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        }).collect();
        let [registry, namespace, model, tag] = parts.as_slice() else { return Ok(()) };
        let name = match (*registry, *namespace) {
            ("registry.ollama.ai", "library") => format!("{model}:{tag}"),
            ("registry.ollama.ai", _) => format!("{namespace}/{model}:{tag}"),
            _ => format!("{registry}/{namespace}/{model}:{tag}"),
        };
        let manifest = fs::read_to_string(path).map_err(|e| at(path, e))?;
        let digests = manifest_digests(&db, &manifest).map_err(|e| format!("Invalid Ollama manifest {}: {e}", path.display()))?;
        for digest in &digests {
            if let Some((_, owners)) = references.get_mut(digest) {
                *owners += 1;
            } else {
                let hex = digest.strip_prefix("sha256:").expect("the manifest reader validates digests");
                let blob = root.join("blobs").join(format!("sha256-{hex}"));
                let bytes = if_present(fs::symlink_metadata(&blob), &blob)?
                    .filter(|meta| meta.is_file()).map_or(0, |meta| meta.len());
                references.insert(digest.clone(), (bytes, 1));
            }
        }
        models.insert(name, digests);
        Ok(())
    })?;

    let mut items = Vec::new();
    for (name, digests) in models {
        let unique = digests.iter().map(|d| references[d]).filter(|&(_, count)| count == 1).map(|(bytes, _)| bytes).sum();
        let mut item = Item::new("ollama", &name, &name, Some(unique));
        item.removal = program.and_then(|program| Action::removal(program, &["rm"], &name));
        items.push(item);
    }
    let shared = references.values().filter(|&&(_, count)| count > 1).map(|&(bytes, _)| bytes).sum();
    if shared > 0 {
        items.push(Item::new("ollama", "shared-blobs", "Shared by several models", Some(shared)));
    }
    // Left by removed models and stopped downloads. Ollama clears them when it starts, so nothing is offered here.
    let mut stored = 0;
    visit_files(&root.join("blobs"), |_, meta| {
        stored += meta.len();
        Ok(())
    })?;
    let unused = stored.saturating_sub(references.values().map(|&(bytes, _)| bytes).sum());
    if unused > 0 {
        items.push(Item::new("ollama", "unused-blobs", "Not part of any model", Some(unused)));
    }
    Ok(items)
}

fn manifest_digests(db: &Connection, manifest: &str) -> Result<HashSet<String>, String> {
    let types: (String, Option<String>, Option<String>) = db.query_row(
        "SELECT json_type(?1), json_type(?1, '$.config'), json_type(?1, '$.layers')",
        [manifest], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).map_err(|e| e.to_string())?;
    if types.0 != "object" || types.1.as_deref().is_some_and(|t| t != "object")
        || types.2.as_deref().is_some_and(|t| t != "array") {
        return Err("expected a config object and an array of layers".into());
    }
    let mut query = db.prepare(
        "SELECT json_extract(value, '$.digest'), json_extract(value, '$.size') FROM (
            SELECT json_extract(?1, '$.config') AS value WHERE json_type(?1, '$.config') = 'object'
            UNION ALL SELECT value FROM json_each(?1, '$.layers')
         )",
    ).map_err(|e| e.to_string())?;
    let rows = query.query_map([manifest], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))
        .map_err(|e| e.to_string())?;
    rows.map(|row| {
        let (digest, _) = row.map_err(|e| e.to_string())?;
        if !digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("expected a SHA-256 blob digest".into());
        }
        Ok(digest)
    }).collect()
}

/// Hugging Face's model repositories in the configured hub cache.
pub(crate) fn hugging_face(home: &Path) -> Reading {
    let root = env_path("HF_HUB_CACHE").unwrap_or_else(|| {
        env_path("HF_HOME").unwrap_or_else(|| home.join(".cache/huggingface")).join("hub")
    });
    read_hugging_face(&root)
}

fn read_hugging_face(root: &Path) -> Reading {
    let folders = match entries(root) {
        Ok(Some(folders)) => folders,
        Ok(None) => return Reading::state(ToolState::NotInstalled),
        Err(e) => return Reading::state(ToolState::Failed(e)),
    };
    Reading::from_items((|| {
        let mut items = Vec::new();
        for folder in folders {
            let name = folder.file_name();
            let Some(repo) = name.to_str().and_then(|name| name.strip_prefix("models--")) else { continue };
            let path = folder.path();
            if folder.file_type().map_err(|e| at(&path, e))?.is_dir() {
                // On systems without symlinks, the hub stores regular files under snapshots.
                let mut bytes = 0;
                for name in ["blobs", "snapshots"] {
                    let child = path.join(name);
                    if if_present(fs::symlink_metadata(&child), &child)?.is_some_and(|meta| meta.is_dir()) {
                        bytes += folder_size(&child)?;
                    }
                }
                let mut item = Item::new("hugging face", repo, repo.replace("--", "/"), Some(bytes));
                item.removal = Some(Removal::Trash(path));
                items.push(item);
            }
        }
        Ok(items)
    })())
}

/// Models under both LM Studio's current and older default locations.
pub(crate) fn lm_studio(home: &Path) -> Reading {
    read_lm_studio(&[home.join(".lmstudio/models"), home.join(".cache/lm-studio/models")])
}

fn read_lm_studio(roots: &[PathBuf]) -> Reading {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let result = (|| {
        for root in roots {
            let Some(root) = if_present(crate::disk::canonical(root), root)? else { continue };
            if !seen.insert(root.clone()) {
                continue;
            }
            for publisher in directories(&root)? {
                for model in directories(&publisher)? {
                    let name = format!("{}/{}", publisher.file_name().unwrap().to_string_lossy(), model.file_name().unwrap().to_string_lossy());
                    let mut item = Item::new("lm studio", model.to_string_lossy(), name, Some(folder_size(&model)?));
                    item.removal = Some(Removal::Trash(model));
                    items.push(item);
                }
            }
        }
        Ok(items)
    })();
    if seen.is_empty() && result.is_ok() {
        Reading::state(ToolState::NotInstalled)
    } else {
        Reading::from_items(result)
    }
}

fn directories(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut folders = Vec::new();
    for entry in entries(root)?.unwrap_or_default() {
        let path = entry.path();
        if entry.file_type().map_err(|e| at(&path, e))?.is_dir() {
            folders.push(path);
        }
    }
    Ok(folders)
}

fn folder_size(root: &Path) -> Result<u64, String> {
    let mut bytes = 0;
    visit_files(root, |_, meta| {
        bytes += meta.len();
        Ok(())
    })?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{Temp, file};

    fn descriptor(hex: char, bytes: usize) -> String {
        let digest = hex.to_string().repeat(64);
        format!(r#"{{"digest":"sha256:{digest}","size":{bytes}}}"#)
    }

    fn manifest(root: &Path, model: &str, config: &str, layers: &str) {
        let path = root.join("manifests").join(model);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!(r#"{{"config":{config},"layers":[{layers}]}}"#)).unwrap();
    }

    #[test]
    fn ollama_counts_each_physical_blob_once_per_cache() {
        let temp = Temp::new("tools-ollama");
        let model_root = temp.0.join("models");
        for (hex, bytes) in [("a", 3), ("b", 5), ("c", 7), ("d", 11), ("f", 17)] {
            file(&model_root.join("blobs").join(format!("sha256-{}", hex.repeat(64))), bytes);
        }
        let shared = descriptor('b', 5);
        let absent = descriptor('e', 13);
        manifest(
            &model_root, "registry.ollama.ai/library/odd name;arg/latest", &descriptor('a', 3),
            &format!("{shared},{shared},{absent}"),
        );
        manifest(
            &model_root, "registry.test/org/second/dev", &descriptor('c', 7),
            &format!("{shared},{}", descriptor('d', 11)),
        );
        let reading = read_ollama(&model_root, Some(Path::new("ollama")));
        assert_eq!(reading.state, ToolState::Ready);
        let items = reading.history().unwrap();
        assert_eq!(items.iter().map(|i| (i.name.as_str(), i.bytes)).collect::<Vec<_>>(), [
            ("odd name;arg:latest", 3), ("registry.test/org/second:dev", 18), ("Shared by several models", 5),
            ("Not part of any model", 17),
        ]);
        let Some(Removal::Command(action)) = &reading.items[0].removal else { panic!() };
        assert!(action.shown().contains("odd name;arg:latest"));
        assert_eq!(reading.items[2].removal, None);
        assert_eq!(read_ollama(&temp.0.join("missing"), None).state, ToolState::NotInstalled);
    }

    #[test]
    fn malformed_manifests_are_reported() {
        let temp = Temp::new("tools-ollama-bad");
        let root = temp.0.join("models");
        manifest(&root, "registry.ollama.ai/library/one/latest", r#"{"digest":"sha256:../outside","size":1}"#, "");
        let reading = read_ollama(&root, None);
        assert!(matches!(reading.state, ToolState::Failed(_)));
        assert_eq!(reading.history(), None);
    }

    #[test]
    fn hugging_face_counts_regular_blob_and_snapshot_files() {
        let temp = Temp::new("tools-hugging-face");
        let folder = temp.0.join("models--an org--a model");
        let blob = folder.join("blobs/hash");
        file(&blob, 123);
        let snapshot = folder.join("snapshots/revision");
        file(&snapshot.join("local copy"), 5);
        #[cfg(unix)]
        for link in ["weights", "another link"] {
            std::os::unix::fs::symlink(&blob, snapshot.join(link)).unwrap();
        }
        file(&temp.0.join("datasets--skip/blobs/hash"), 123);
        let reading = read_hugging_face(&temp.0);
        let [item] = reading.items.as_slice() else { panic!() };
        assert_eq!(item.stored.name, "an org/a model");
        assert_eq!(item.stored.bytes, 128);
        assert_eq!(item.removal, Some(Removal::Trash(folder)));
    }

    #[test]
    fn lm_studio_reads_both_roots_and_uses_the_model_folder_for_trash() {
        let temp = Temp::new("tools-lm");
        let first = temp.0.join(".lmstudio/models/team/model name");
        let second = temp.0.join(".cache/lm-studio/models/team/model name");
        file(&first.join("weights.gguf"), 50);
        file(&second.join("subdir/weights.gguf"), 70);
        let reading = lm_studio(&temp.0);
        let [first_item, second_item] = reading.items.as_slice() else { panic!() };
        assert_eq!(first_item.stored.name, "team/model name");
        assert_eq!(first_item.stored.bytes, 50);
        assert_eq!(second_item.stored.bytes, 70);
        assert_ne!(first_item.stored.id, second_item.stored.id);
        assert_eq!(first_item.removal, Some(Removal::Trash(first)));
        assert_eq!(second_item.removal, Some(Removal::Trash(second)));
    }
}
