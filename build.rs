//! Gives the Windows program its icon and the details Explorer shows.

fn main() {
    println!("cargo::rerun-if-changed=assets/icons/disk-timeline.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icons/disk-timeline.ico")
        .set("ProductName", "Disk Timeline")
        .set("FileDescription", "Disk Timeline")
        .compile()
        .expect("the icon goes into the program");
}
