pub mod cell;
pub mod formatter;
pub mod page;
pub mod parser;
pub mod protocols;
pub mod search;
pub mod terminal;
pub mod tmux;
mod zlib;

pub use cell::{
    Cell, Color, GraphemePool, HyperlinkEntry, HyperlinkPool, Style, StyleFlags, StyleTable,
    UnderlineStyle,
};
pub use formatter::{FormatKind, format_screen, format_selection};
pub use page::{PageMemoryStats, PageRing, RowMeta, SemanticZone};
pub use protocols::{
    DEFAULT_KITTY_IMAGE_STORAGE_LIMIT, KITTY_UNICODE_PLACEHOLDER, KeyEventKind, KeyMods,
    KittyAnimationFrame, KittyAnimationState, KittyClipboardEvent, KittyGraphicsStore, KittyImage,
    KittyImageFormat, KittyKeyboardFlags, KittyPlacement, KittyVirtualPlacement, MouseButtonKind,
    PromptBlock, PromptBlockIndex, ResolvedUnicodePlacement, TermKey, encode_key_event,
    encode_key_event_full, encode_mouse_event, kitty_diacritic_index,
};
pub use search::{SearchEngine, SearchMatch};
pub use terminal::{
    Cursor, CursorStyle, GraphemeWidthMethod, KittyTextSizing, MouseTrackingMode, ProgressReport,
    Selection, Terminal, TerminalModes,
};
pub use tmux::{TmuxEvent, TmuxParser};
