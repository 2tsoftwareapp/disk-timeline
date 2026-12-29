//! 16 point stroke icons, tinted with `.color()`.

use rune::Icon;

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

pub static FOLDER: Icon = icon(
    "folder",
    r#"<path d="M1.75 4.25C1.75 3.42 2.42 2.75 3.25 2.75H6L7.5 4.5H12.75C13.58 4.5 14.25 5.17 14.25 6V11.75C14.25 12.58 13.58 13.25 12.75 13.25H3.25C2.42 13.25 1.75 12.58 1.75 11.75V4.25Z" stroke="currentColor" stroke-linejoin="round"/>"#,
);

pub static FILE: Icon = icon(
    "file",
    r#"<path d="M4 1.75H9L12.5 5.25V14.25H4V1.75ZM9 1.75V5.25H12.5" stroke="currentColor" stroke-linejoin="round"/>"#,
);

pub static OPEN: Icon = icon(
    "open-external",
    r#"<path d="M9.5 2.5H13.5V6.5M13.5 2.5L7.5 8.5M12 9.5V13H3V4H6.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static TRASH: Icon = icon(
    "trash",
    r#"<path d="M2.5 4.25H13.5M6 4.25V2.5H10V4.25M3.75 4.25L4.5 13.75H11.5L12.25 4.25M6.5 6.5V11.5M9.5 6.5V11.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static CALENDAR: Icon = icon(
    "calendar",
    r#"<path d="M2.5 3.5H13.5V13.5H2.5V3.5ZM2.5 6.5H13.5M5.5 2V5M10.5 2V5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static LEFT: Icon = icon(
    "chevron-left",
    r#"<path d="M10 4L6 8L10 12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static RIGHT: Icon = icon(
    "chevron-right",
    r#"<path d="M6 4L10 8L6 12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static CHEVRON: Icon = icon(
    "chevron-down",
    r#"<path d="M4 6L8 10L12 6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static SLIDERS: Icon = icon(
    "sliders",
    r#"<path d="M2 5H8.5M12.5 5H14M2 11H3.5M7.5 11H14M12.5 5A2 2 0 1 1 8.5 5A2 2 0 1 1 12.5 5M7.5 11A2 2 0 1 1 3.5 11A2 2 0 1 1 7.5 11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static SAVE: Icon = icon(
    "save",
    r#"<path d="M8 2.5V9.5M5 6.75L8 9.75L11 6.75M2.5 10.5V13.5H13.5V10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static CLOSE: Icon = icon(
    "close",
    r#"<path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-linecap="round"/>"#,
);

pub static MINUS: Icon = icon("minus", r#"<path d="M4 8H12" stroke="currentColor" stroke-linecap="round"/>"#);

pub static PLUS: Icon = icon("plus", r#"<path d="M4 8H12M8 4V12" stroke="currentColor" stroke-linecap="round"/>"#);
