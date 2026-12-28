//! The services the app takes from the machine it runs on, in one place so that the browser build (`docs/71-browser-host.md`) has an
//! equivalent for each and the rest of the app does not ask "which platform?".
//!
//! Stage 2 of that plan. What is here: the wall clock and dropped files. What the other services do in the browser, and why they need no
//! code here yet:
//! - Settings and recent files (`settings.rs`): `settings::file` answers `None` when there is no folder (no `APPDATA`, no `HOME`, no program
//!   path, as in the browser); the app then remembers nothing between runs and says so. Stage 3 stores them in the browser instead.
//! - File dialogs (`main.rs`, `file_dialog`): drawings, stencils and model JSON come through `request_pick`; the other opens cannot be
//!   served in the browser yet and say so through `unavailable` (docs/71, stage 5).
//! - Clipboard and theme: `egui` and `eframe` provide both in the browser.
//! - The title bar: the browser draws the page, so there is no window to draw a title bar or window buttons for (`titlebar::own_title_bar`).
use std::path::PathBuf;
use std::time::SystemTime;

/// The wall clock. `SystemTime::now()` panics in the browser; there the time comes from the page's `Date`.
pub(crate) fn now() -> SystemTime {
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now()
    }
    #[cfg(target_arch = "wasm32")]
    {
        SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(js_sys::Date::now().max(0.0) as u64)
    }
}

/// What a file the user brought in is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A drawing to open (File > Open, or a file dropped on the window).
    Drawing,
    /// A stencil to open in the Shapes pane.
    Stencil,
    /// A LayoutCraft model JSON file to open as a new drawing.
    Model,
    /// A picture or SVG file to put on the shown page (Insert > Picture).
    Picture,
    /// A CSV or workbook file for the window that makes shapes from a table.
    Table,
    /// The same for the window that links data to shapes.
    LinkTable,
    /// A drawing file to check for damage (File > Check a file).
    Check,
    /// A drawing file to open a repaired copy of (File > Open and Repair).
    Repair,
    /// A drawing to compare the open one with (Review > Compare File).
    Compare,
    /// A drawing to open in a new tab.
    NewTab,
    /// A template file to start a new drawing from.
    Template,
    /// An SVG file to make a new stencil from.
    StencilSvg,
}

impl Pick {
    /// The file types the browser's chooser offers.
    #[cfg(target_arch = "wasm32")]
    fn accept(self) -> &'static str {
        match self {
            Pick::Drawing => ".vsdx,.vstx,.vsdm,.vstm,.vsd,.vss,.vst,.vdx,.vsx,.vtx,.excalidraw,.drawio,.bpmn,.bpm,.xpdl,.dxf,.mmd,.mermaid,.dot,.gv,.graphml,.json",
            Pick::Stencil => ".vssx,.vss,.vsx",
            Pick::Model => ".json",
            Pick::Picture => ".png,.jpg,.jpeg,.gif,.bmp,.svg",
            Pick::Table | Pick::LinkTable => ".csv,.tsv,.txt,.xlsx,.xlsm,.xltx,.xltm,.xlsb,.ods",
            Pick::Check | Pick::Repair => ".vsdx,.vstx,.vsdm,.vstm,.vssx",
            Pick::Compare => ".vsdx,.vstx,.vsdm,.vstm,.vsd,.vdx",
            Pick::NewTab => Pick::Drawing.accept(),
            Pick::Template => ".vstx,.vst,.vtx,.vsdx",
            Pick::StencilSvg => ".svg",
        }
    }
}

/// A file read in the browser: what it is for, its name and its bytes (or why they could not be read).
pub(crate) struct Read {
    pub kind: Pick,
    pub name: PathBuf,
    pub bytes: Result<Vec<u8>, String>,
}

/// The files dropped on the window in this frame. On the desktop they are paths to read. In the browser a path is only a name: the
/// contents are read in the background (the browser reads files asynchronously) and come back through [`finished_reads`], so this list is
/// empty there.
pub(crate) fn dropped_paths(ctx: &eframe::egui::Context) -> Vec<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        ctx.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let name = file.path().to_path_buf();
                let bytes = file.bytes_async().await;
                READY.with(|ready| ready.borrow_mut().push(Read { kind: Pick::Drawing, name, bytes }));
                ctx.request_repaint();
            });
        }
        Vec::new()
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static READY: std::cell::RefCell<Vec<Read>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Files whose contents have been read since the last call. Always empty on the desktop, where dialogs and drops give paths.
pub(crate) fn finished_reads() -> Vec<Read> {
    #[cfg(target_arch = "wasm32")]
    {
        READY.with(|ready| std::mem::take(&mut *ready.borrow_mut()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Vec::new()
    }
}

/// Asks the person for a file of `kind`. In the browser this opens the browser's file chooser and the answer comes back through
/// [`finished_reads`]; the desktop's dialogs answer at once, so this does nothing there.
pub(crate) fn request_pick(ctx: &eframe::egui::Context, kind: Pick) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return;
        };
        let Some(input) = document.create_element("input").ok().and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok()) else {
            return;
        };
        input.set_type("file");
        input.set_accept(kind.accept());
        let chosen = input.clone();
        let ctx = ctx.clone();
        let on_change = wasm_bindgen::closure::Closure::once(move || {
            let Some(file) = chosen.files().and_then(|files| files.get(0)) else {
                return;
            };
            wasm_bindgen_futures::spawn_local(async move {
                let name = PathBuf::from(file.name());
                let bytes = match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                    Ok(buffer) => Ok(js_sys::Uint8Array::new(&buffer).to_vec()),
                    Err(_) => Err(crate::i18n::tr("host.the_browser_could_not_read_the")),
                };
                READY.with(|ready| ready.borrow_mut().push(Read { kind, name, bytes }));
                ctx.request_repaint();
            });
        });
        input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
        on_change.forget();
        input.click();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (ctx, kind);
    }
}

/// Writes `bytes` as the file `path`. On the desktop that is a crash-safe write; in the browser there is no folder to write to, so the
/// file name of `path` becomes a download (the browser decides where it goes, and may ask).
pub(crate) fn write_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        craft_atomic::atomic_write(path, bytes)
    }
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        let name = path.file_name().map_or_else(|| "drawing".to_string(), |name| name.to_string_lossy().to_string());
        let failed = |what: &str| std::io::Error::other(crate::i18n::trf("host.the_browser_could_not_start_the", &[("what", &what.to_string())]));
        let parts = js_sys::Array::new();
        parts.push(&js_sys::Uint8Array::from(bytes));
        let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(|_| failed("blob"))?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| failed("address"))?;
        let anchor = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.create_element("a").ok())
            .and_then(|element| element.dyn_into::<web_sys::HtmlAnchorElement>().ok())
            .ok_or_else(|| failed("link"))?;
        anchor.set_href(&url);
        anchor.set_download(&name);
        anchor.click();
        let _ = web_sys::Url::revoke_object_url(&url);
        Ok(())
    }
}

/// The page's local storage (where the browser build keeps the settings), if the browser gives it.
#[cfg(target_arch = "wasm32")]
pub(crate) fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

// --- the linchange Craft host bridge -------------------------------------------------------
//
// When linchange's Files embeds this page (`?host=parent`), the download-only file flow of the
// browser host gives way to the host's own: the document to open arrives as a `layoutcraft:open`
// message and a saved drawing goes back as `layoutcraft:save`, so Files stores it with its
// conflict-safe write. The bridge only connects between two windows of the same origin; on its
// own the page keeps the chooser-and-download flow of docs/71. Exports, model JSON, CSV lists and
// stencils stay downloads: only the drawing's own package travels over the bridge.

/// Whether the page's address asks for the linchange host bridge (`?host=parent`).
pub(crate) fn wants_host(search: &str) -> bool {
    search.trim_start_matches('?').split('&').any(|pair| pair == "host=parent")
}

/// The file name of a host-sent document: a name, never a path (the host sends drive file names).
fn safe_file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    if name.is_empty() {
        "drawing.vsdx".to_string()
    } else {
        name.to_string()
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// The parent window that hosts this page, with its origin, once [`connect_host`] accepted it.
    static HOST: std::cell::RefCell<Option<(web_sys::Window, String)>> = const { std::cell::RefCell::new(None) };
    /// The drawings the host has sent since the last [`host_open_reads`].
    static HOST_OPEN: std::cell::RefCell<Vec<Read>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The last dirty state told to the host, so an unchanged state is not sent again.
    static HOST_DIRTY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Connect the Craft host bridge when linchange's Files frames this page: remember the parent,
/// queue the document it sends and announce readiness. Does nothing when the page runs on its own
/// or is framed by another origin (the message's origin and source are checked on every message).
pub(crate) fn connect_host(ctx: &eframe::egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast as _;
        use wasm_bindgen::JsValue;
        let Some(window) = web_sys::window() else { return };
        let Ok(search) = window.location().search() else { return };
        if !wants_host(&search) {
            return;
        }
        let Some(parent) = window.parent().ok().flatten() else { return };
        if js_sys::Object::is(&parent, &window) {
            return;
        }
        let Ok(origin) = window.location().origin() else { return };
        if origin == "null" || parent.location().origin().ok().as_deref() != Some(origin.as_str()) {
            return;
        }
        let parent_listener = parent.clone();
        let origin_listener = origin.clone();
        let ctx = ctx.clone();
        let on_message = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            if event.origin() != origin_listener {
                return;
            }
            if !event.source().is_some_and(|source| js_sys::Object::is(&source, &parent_listener)) {
                return;
            }
            let data = event.data();
            let kind = js_sys::Reflect::get(&data, &JsValue::from_str("type"))
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default();
            if kind != "layoutcraft:open" {
                return;
            }
            let name = js_sys::Reflect::get(&data, &JsValue::from_str("name"))
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_else(|| "drawing.vsdx".to_string());
            let bytes = js_sys::Reflect::get(&data, &JsValue::from_str("bytes"))
                .ok()
                // the host sends the document as a transferable ArrayBuffer; Uint8Array::new
                // takes an ArrayBuffer or a typed array, and neither may be something else
                .filter(|value| value.dyn_ref::<js_sys::ArrayBuffer>().is_some() || value.dyn_ref::<js_sys::Uint8Array>().is_some())
                .map(|value| js_sys::Uint8Array::new(&value).to_vec());
            if let Some(bytes) = bytes {
                HOST_OPEN.with(|open| {
                    open.borrow_mut().push(Read { kind: Pick::Drawing, name: std::path::PathBuf::from(safe_file_name(&name)), bytes: Ok(bytes) })
                });
                ctx.request_repaint();
            }
        });
        let _ = window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref());
        on_message.forget();
        HOST.with(|host| *host.borrow_mut() = Some((parent, origin)));
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("type"), &JsValue::from_str("layoutcraft:ready"));
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("version"), &JsValue::from_str("1"));
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("appVersion"), &JsValue::from_str(env!("CARGO_PKG_VERSION")));
        let _ = host_post(&message.into(), None);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
    }
}

/// Whether the Craft host bridge is connected (linchange's Files framed this page with
/// `?host=parent` and the same origin).
pub(crate) fn hosted() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        HOST.with(|host| host.borrow().is_some())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Send a message to the hosting linchange window, moving `transfer` with it. `Err` when no host
/// is connected or the post failed.
#[cfg(target_arch = "wasm32")]
fn host_post(message: &wasm_bindgen::JsValue, transfer: Option<&js_sys::ArrayBuffer>) -> Result<(), String> {
    HOST.with(|host| {
        let Some((parent, origin)) = host.borrow().clone() else {
            return Err("the page is not hosted by linchange".to_string());
        };
        let result = match transfer {
            Some(buffer) => parent.post_message_with_transfer(message, &origin, &js_sys::Array::of1(buffer)),
            None => parent.post_message(message, &origin),
        };
        result.map_err(|error| format!("{error:?}"))
    })
}

/// The drawings the host has sent since the last call, ready for [`finished_reads`]-style
/// handling. Always empty when the page is not hosted.
pub(crate) fn host_open_reads() -> Vec<Read> {
    #[cfg(target_arch = "wasm32")]
    {
        HOST_OPEN.with(|open| std::mem::take(&mut *open.borrow_mut()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Vec::new()
    }
}

/// Tell the host whether the shown drawing has unsaved changes; an unchanged state is not sent
/// again. Does nothing when the page is not hosted.
pub(crate) fn host_dirty(dirty: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsValue;
        if HOST_DIRTY.with(|last| last.get()) == Some(dirty) {
            return;
        }
        HOST_DIRTY.with(|last| last.set(Some(dirty)));
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("type"), &JsValue::from_str("layoutcraft:dirty"));
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("dirty"), &JsValue::from_bool(dirty));
        let _ = host_post(&message.into(), None);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = dirty;
    }
}

/// Send a saved drawing to the host. `save_as` false replaces the document the host opened; true
/// (Save as) asks the host for a new file. `Err` when the page is not hosted or the post failed.
pub(crate) fn host_save(name: &str, bytes: &[u8], save_as: bool) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsValue;
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("type"), &JsValue::from_str("layoutcraft:save"));
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("name"), &JsValue::from_str(name));
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("bytes"), &buffer.clone());
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("saveAs"), &JsValue::from_bool(save_as));
        host_post(&message.into(), Some(&buffer)).map_err(std::io::Error::other)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (name, bytes, save_as);
        Err(std::io::Error::other("the page is not hosted by linchange"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_clock_is_after_the_year_2020_and_does_not_go_backwards() {
        let first = super::now();
        let second = super::now();
        assert!(second >= first);
        let seconds = first.duration_since(std::time::UNIX_EPOCH).expect("after 1970").as_secs();
        assert!(seconds > 1_577_836_800, "the clock reads {seconds} s");
    }

    #[test]
    fn the_host_bridge_only_starts_when_the_address_asks_for_it() {
        assert!(super::wants_host("?host=parent&author=ada"));
        assert!(super::wants_host("host=parent"));
        assert!(!super::wants_host(""));
        assert!(!super::wants_host("?open=a.vsdx"));
        assert!(!super::wants_host("?hosted=parent"));
        assert!(!super::wants_host("?xhost=parent"));
    }

    #[test]
    fn a_host_sent_name_is_a_name_and_never_a_path() {
        assert_eq!(super::safe_file_name("Drawing.vsdx"), "Drawing.vsdx");
        assert_eq!(super::safe_file_name("/drive/Drawing.vsdx"), "Drawing.vsdx");
        assert_eq!(super::safe_file_name("..\\drive\\Drawing.vsdx"), "Drawing.vsdx");
    }

    #[test]
    fn an_empty_host_sent_name_falls_back_to_a_drawing() {
        assert_eq!(super::safe_file_name(""), "drawing.vsdx");
        assert_eq!(super::safe_file_name("  /  "), "drawing.vsdx");
    }
}

std::thread_local! {
    static UNAVAILABLE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A command asked for something the browser build cannot do yet (a file dialog other than the drawing and stencil choosers). The words
/// name the command; the app shows them in the status line through `take_unavailable` (AGENTS rule 7: no silent "nothing chosen").
#[cfg(target_arch = "wasm32")]
pub(crate) fn unavailable(what: &str) {
    UNAVAILABLE.with(|slot| *slot.borrow_mut() = Some(what.to_string()));
}

/// Whether files are named by paths that can be typed, listed and opened again: not in the browser.
pub(crate) fn has_file_paths() -> bool {
    !cfg!(target_arch = "wasm32")
}

/// What to say where a list read from a folder is empty because this host has no folders to read; `None` on the desktop.
pub(crate) fn no_folders_note() -> Option<String> {
    cfg!(target_arch = "wasm32").then_some(crate::i18n::tr("host.my_shapes_folders_are_not_available"))
}

/// The command that could not be served since the last call, if any.
pub(crate) fn take_unavailable() -> Option<String> {
    UNAVAILABLE.with(|slot| slot.borrow_mut().take())
}
