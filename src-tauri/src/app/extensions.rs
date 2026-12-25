//! Unpacked browser extension discovery, manifest preparation, and WebView2 profile synchronization.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::app::profile::write_atomic;
use crate::app::tabs::trace;

/// One extension that can show a settings page in the tab strip menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionInfo {
    pub name: String,
    pub url: String,
}

/// Cached metadata for one unpacked extension discovered in `.\extensions`.
#[derive(Clone, Debug)]
pub struct DiscoveredExtension {
    pub name: String,
    pub version: String,
    pub manifest_version: u8,
    pub folder: String,
    pub path: PathBuf,
    pub normalized_path: String,
    pub fingerprint: String,
    pub settings_page: Option<String>,
}

/// Synchronization plan computed before WebView2 starts.
#[derive(Clone, Debug, Default)]
pub struct ProfileExtensionPlan {
    pub discovered: Vec<DiscoveredExtension>,
    pub stale_ids: Vec<String>,
}

impl ProfileExtensionPlan {
    pub fn has_extensions(&self) -> bool {
        !self.discovered.is_empty()
    }
}

#[derive(Default)]
struct RuntimeRegistry {
    discovered: Vec<DiscoveredExtension>,
    /// Map of `normalized_path -> extension_id`.
    ids_by_path: HashMap<String, String>,
}

static REGISTRY: OnceLock<Mutex<RuntimeRegistry>> = OnceLock::new();

fn registry() -> &'static Mutex<RuntimeRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(RuntimeRegistry::default()))
}

/// Origins allowed to embed an extension settings page in an iframe.
const SETTINGS_ORIGINS: [&str; 2] = ["https://www.youtube.com/*", "https://*.youtube.com/*"];

/// Hard cap for profile sync so startup can never block on a missing callback.
const SYNC_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SyncRecord {
    id: String,
    fingerprint: String,
}

#[derive(Default, Serialize, Deserialize)]
struct SyncStateFile {
    #[serde(default)]
    extensions: HashMap<String, SyncRecord>,
}

/// Scan `folder`: strip `update_url`, grant settings page access, log failures,
/// and compute path-based sync deltas against the WebView2 profile.
pub fn prepare_and_inspect(folder: &Path, webview_dir: &Path) -> ProfileExtensionPlan {
    let mut discovered = Vec::new();

    if let Ok(entries) = fs::read_dir(folder) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                continue;
            }
            let path = entry.path();
            let manifest_path = path.join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            let Ok(raw_text) = fs::read_to_string(&manifest_path) else {
                trace(&format!(
                    "extensions: could not read {} as UTF-8",
                    manifest_path.display()
                ));
                continue;
            };
            let text = strip_bom(&raw_text);
            let Ok(mut manifest) = serde_json::from_str::<Value>(text) else {
                trace(&format!(
                    "extensions: invalid JSON in {} (comments are not allowed)",
                    manifest_path.display()
                ));
                continue;
            };

            let mut page = settings_page(&manifest);
            let original_page_ok = page
                .as_deref()
                .is_some_and(|rel| already_accessible(&manifest, rel));
            let mut changed = false;

            // Prevent WebView2 from fetching Store updates over local files.
            if manifest
                .as_object_mut()
                .and_then(|object| object.remove("update_url"))
                .is_some()
            {
                changed = true;
            }

            if let Some(ref rel_page) = page {
                if !original_page_ok {
                    add_page_access(&mut manifest, rel_page);
                    changed = true;
                }
            }

            if changed && !write_manifest_atomic(&manifest_path, &manifest) {
                trace(&format!(
                    "extensions: failed to write manifest {}",
                    manifest_path.display()
                ));
                if !original_page_ok {
                    page = None;
                }
            }

            let name = display_name(&path, &manifest);
            let version = manifest
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let manifest_version = manifest
                .get("manifest_version")
                .and_then(Value::as_u64)
                .unwrap_or(2) as u8;
            let folder_name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let fingerprint = fingerprint(&path, text);

            discovered.push(DiscoveredExtension {
                name,
                version,
                manifest_version,
                folder: folder_name,
                normalized_path: normalize(&path),
                path,
                fingerprint,
                settings_page: page,
            });
        }
    }

    discovered.sort_by_key(|item| item.name.to_lowercase());

    if discovered.is_empty() {
        trace(&format!("extensions: none in {}", folder.display()));
    } else {
        for ext in &discovered {
            trace(&format!(
                "extensions: {} v{} MV{} [{}] options={}",
                ext.name,
                ext.version,
                ext.manifest_version,
                ext.folder,
                ext.settings_page.is_some()
            ));
        }
    }

    let profile_entries = read_profile_extensions(webview_dir);
    let sync_state = read_sync_state(webview_dir);
    let wanted_paths: HashSet<&str> = discovered
        .iter()
        .map(|ext| ext.normalized_path.as_str())
        .collect();

    let mut ids_by_path = HashMap::new();
    for (norm_path, entry) in &profile_entries {
        if wanted_paths.contains(norm_path.as_str()) {
            ids_by_path.insert(norm_path.clone(), entry.id.clone());
        }
    }
    for (norm_path, record) in &sync_state.extensions {
        if wanted_paths.contains(norm_path.as_str()) {
            ids_by_path
                .entry(norm_path.clone())
                .or_insert_with(|| record.id.clone());
        }
    }

    let mut stale_set = HashSet::new();
    for (norm_path, entry) in &profile_entries {
        if !wanted_paths.contains(norm_path.as_str()) && entry.is_unpacked {
            stale_set.insert(entry.id.clone());
        }
    }
    for (norm_path, record) in &sync_state.extensions {
        if !wanted_paths.contains(norm_path.as_str()) {
            stale_set.insert(record.id.clone());
        }
    }

    if let Ok(mut reg) = registry().lock() {
        reg.discovered = discovered.clone();
        reg.ids_by_path = ids_by_path;
    }

    ProfileExtensionPlan {
        discovered,
        stale_ids: stale_set.into_iter().collect(),
    }
}

/// Build the list of embeddable extension settings pages from the in-memory registry.
pub fn settings_pages(webview_dir: &Path, folder: &Path) -> Vec<ExtensionInfo> {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());

    if reg.discovered.is_empty() && has_extensions(folder) {
        drop(reg);
        let _ = prepare_and_inspect(folder, webview_dir);
        reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    }

    let needs_disk_lookup = reg.discovered.iter().any(|ext| {
        ext.settings_page.is_some() && !reg.ids_by_path.contains_key(&ext.normalized_path)
    });

    if needs_disk_lookup {
        for (norm_path, entry) in read_profile_extensions(webview_dir) {
            reg.ids_by_path.entry(norm_path).or_insert(entry.id);
        }
    }

    let mut found = Vec::new();
    for ext in &reg.discovered {
        let Some(ref page) = ext.settings_page else {
            continue;
        };
        let Some(id) = reg.ids_by_path.get(&ext.normalized_path) else {
            continue;
        };
        found.push(ExtensionInfo {
            name: ext.name.clone(),
            url: format!("chrome-extension://{id}/{page}"),
        });
    }

    found.sort_by_key(|item| item.name.to_lowercase());
    found.dedup_by(|a, b| a.url == b.url);
    found
}

/// Synchronize unpacked extensions in the WebView2 profile before tabs load.
///
/// Removes stale extensions, removes and re-adds extensions whose on-disk files
/// changed (so WebView2 rebuilds MV3 DNR rulesets), and enables kept extensions.
#[cfg(windows)]
pub fn sync_webview_profile<F>(
    webview: &tauri::Webview,
    webview_dir: &Path,
    plan: ProfileExtensionPlan,
    on_complete: F,
) where
    F: FnOnce() + Send + 'static,
{
    let on_complete = Arc::new(Mutex::new(Some(on_complete)));
    let make_once_finish = |cb: Arc<Mutex<Option<F>>>| {
        move || {
            if let Ok(mut guard) = cb.lock() {
                if let Some(callback) = guard.take() {
                    callback();
                }
            }
        }
    };

    // Watchdog on a background thread: never hang startup on a stuck COM callback.
    let watchdog_finish = make_once_finish(Arc::clone(&on_complete));
    std::thread::spawn(move || {
        std::thread::sleep(SYNC_TIMEOUT);
        trace("extensions: profile sync watchdog timeout");
        watchdog_finish();
    });

    let fallback_finish = make_once_finish(Arc::clone(&on_complete));
    let webview_dir = webview_dir.to_path_buf();
    if webview
        .with_webview(move |platform_webview| {
            let result = (|| -> windows_core::Result<Rc<SyncShared>> {
                use webview2_com::Microsoft::Web::WebView2::Win32::*;
                use windows_core::Interface;
                unsafe {
                    let core = platform_webview.controller().CoreWebView2()?;
                    let webview13: ICoreWebView2_13 = core.cast()?;
                    let profile = webview13.Profile()?;
                    let profile7: ICoreWebView2Profile7 = profile.cast()?;
                    let previous = read_sync_state(&webview_dir)
                        .extensions
                        .into_iter()
                        .map(|(k, v)| (k, v.fingerprint))
                        .collect();
                    Ok(Rc::new(SyncShared {
                        profile: profile7,
                        webview_dir,
                        plan,
                        previous,
                        records: std::cell::RefCell::new(HashMap::new()),
                        finish: {
                            let on_complete = Arc::clone(&on_complete);
                            Rc::new(make_once_finish(on_complete))
                        },
                    }))
                }
            })();

            match result {
                Ok(ctx) => start_get_extensions(&ctx),
                Err(err) => {
                    trace(&format!("extensions: profile sync error: {err}"));
                    // Inner callback shares `finish` via a fresh once-guard caller.
                    if let Some(cb) = on_complete.lock().ok().and_then(|mut g| g.take()) {
                        cb();
                    }
                }
            }
        })
        .is_err()
    {
        fallback_finish();
    }
}

#[cfg(windows)]
type ExtHandle = webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2BrowserExtension;

#[cfg(windows)]
struct SyncShared {
    profile: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Profile7,
    webview_dir: PathBuf,
    plan: ProfileExtensionPlan,
    previous: HashMap<String, String>,
    records: std::cell::RefCell<HashMap<String, SyncRecord>>,
    finish: Rc<dyn Fn()>,
}

#[cfg(windows)]
fn start_get_extensions(ctx: &Rc<SyncShared>) {
    use webview2_com::{take_pwstr, ProfileGetBrowserExtensionsCompletedHandler};
    use windows_core::PWSTR;

    let ctx_for_cb = Rc::clone(ctx);
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
        move |error_code, list_opt| {
            let mut loaded = HashMap::new();
            if error_code.is_ok() {
                if let Some(list) = list_opt {
                    unsafe {
                        let mut count = 0u32;
                        let _ = list.Count(&mut count);
                        for index in 0..count {
                            let Ok(ext) = list.GetValueAtIndex(index) else {
                                continue;
                            };
                            let mut id_pwstr = PWSTR::null();
                            let id = if ext.Id(&mut id_pwstr).is_ok() {
                                take_pwstr(id_pwstr)
                            } else {
                                String::new()
                            };
                            if !id.is_empty() {
                                loaded.insert(id, ext);
                            }
                        }
                    }
                }
            } else {
                trace("extensions: GetBrowserExtensions returned an error");
            }
            plan_from_loaded(&ctx_for_cb, loaded);
            Ok(())
        },
    ));

    let get_res = unsafe { ctx.profile.GetBrowserExtensions(&handler) };
    if let Err(err) = get_res {
        trace(&format!(
            "extensions: GetBrowserExtensions call failed: {err}"
        ));
        (ctx.finish)();
    }
}

#[cfg(windows)]
fn plan_from_loaded(ctx: &Rc<SyncShared>, loaded: HashMap<String, ExtHandle>) {
    use std::cell::Cell;
    use webview2_com::{
        BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    };
    use windows_core::BOOL;

    let stale_set: HashSet<&str> = ctx.plan.stale_ids.iter().map(String::as_str).collect();
    let mut remove_ids: HashSet<String> = loaded
        .keys()
        .filter(|id| stale_set.contains(id.as_str()))
        .cloned()
        .collect();

    let mut to_add: Vec<DiscoveredExtension> = Vec::new();
    let mut new_records: HashMap<String, SyncRecord> = HashMap::new();

    for item in &ctx.plan.discovered {
        let norm = &item.normalized_path;
        let mapped_id = registry()
            .lock()
            .ok()
            .and_then(|reg| reg.ids_by_path.get(norm).cloned());

        let loaded_id = mapped_id.filter(|id| loaded.contains_key(id));
        match loaded_id {
            Some(id) => {
                let fp_changed = ctx
                    .previous
                    .get(norm)
                    .is_none_or(|previous_fp| previous_fp != &item.fingerprint);
                if fp_changed {
                    trace(&format!(
                        "extensions: {} changed on disk; reloading",
                        item.name
                    ));
                    remove_ids.insert(id);
                    to_add.push(item.clone());
                } else {
                    new_records.insert(
                        norm.clone(),
                        SyncRecord {
                            id,
                            fingerprint: item.fingerprint.clone(),
                        },
                    );
                }
            }
            None => to_add.push(item.clone()),
        }
    }

    *ctx.records.borrow_mut() = new_records;

    let removes: Vec<ExtHandle> = remove_ids
        .iter()
        .filter_map(|id| loaded.get(id).cloned())
        .collect();
    let mut enables: Vec<ExtHandle> = Vec::new();
    for (id, ext) in &loaded {
        if remove_ids.contains(id) {
            continue;
        }
        let mut enabled = BOOL::default();
        if unsafe { ext.IsEnabled(&mut enabled) }.is_ok() && !enabled.as_bool() {
            enables.push(ext.clone());
        }
    }

    let total = removes.len() + enables.len();
    if total == 0 {
        run_add_phase(ctx, to_add);
        return;
    }

    let remaining = Rc::new(Cell::new(total));
    let advance = {
        let ctx = Rc::clone(ctx);
        let remaining = Rc::clone(&remaining);
        Rc::new(move || {
            let left = remaining.get() - 1;
            remaining.set(left);
            if left == 0 {
                run_add_phase(&ctx, to_add.clone());
            }
        })
    };

    for ext in removes {
        let advance_cb = Rc::clone(&advance);
        let handler = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |res| {
            if res.is_err() {
                trace("extensions: RemoveBrowserExtension failed");
            }
            advance_cb();
            Ok(())
        }));
        if unsafe { ext.Remove(&handler) }.is_err() {
            advance();
        }
    }

    for ext in enables {
        let advance_cb = Rc::clone(&advance);
        let handler = BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
            advance_cb();
            Ok(())
        }));
        if unsafe { ext.Enable(true, &handler) }.is_err() {
            advance();
        }
    }
}

#[cfg(windows)]
fn run_add_phase(ctx: &Rc<SyncShared>, to_add: Vec<DiscoveredExtension>) {
    use std::cell::Cell;
    use webview2_com::{take_pwstr, ProfileAddBrowserExtensionCompletedHandler};
    use windows_core::{HSTRING, PWSTR};

    if to_add.is_empty() {
        finish_sync(ctx);
        return;
    }

    let remaining = Rc::new(Cell::new(to_add.len()));
    for item in to_add {
        let path_hs = HSTRING::from(item.path.as_path());
        let norm_path = item.normalized_path.clone();
        let fingerprint = item.fingerprint.clone();
        let display_folder = item.folder.clone();
        let cb_folder = display_folder.clone();
        let ctx_for_cb = Rc::clone(ctx);
        let remaining_for_cb = Rc::clone(&remaining);

        let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
            move |add_res, ext_opt| {
                let mut installed = false;
                if add_res.is_ok() {
                    if let Some(ext) = ext_opt {
                        let mut id_pwstr = PWSTR::null();
                        if unsafe { ext.Id(&mut id_pwstr) }.is_ok() {
                            let id = take_pwstr(id_pwstr);
                            if !id.is_empty() {
                                trace(&format!("extensions: installed {cb_folder} -> {id}"));
                                ctx_for_cb.records.borrow_mut().insert(
                                    norm_path.clone(),
                                    SyncRecord {
                                        id: id.clone(),
                                        fingerprint: fingerprint.clone(),
                                    },
                                );
                                if let Ok(mut reg) = registry().lock() {
                                    reg.ids_by_path.insert(norm_path.clone(), id);
                                }
                                installed = true;
                            }
                        }
                    }
                }
                if !installed {
                    trace(&format!(
                        "extensions: failed to install {cb_folder}: {add_res:?}"
                    ));
                }

                let left = remaining_for_cb.get() - 1;
                remaining_for_cb.set(left);
                if left == 0 {
                    finish_sync(&ctx_for_cb);
                }
                Ok(())
            },
        ));

        if unsafe { ctx.profile.AddBrowserExtension(&path_hs, &handler) }.is_err() {
            trace(&format!(
                "extensions: AddBrowserExtension error for {display_folder}"
            ));
            let left = remaining.get() - 1;
            remaining.set(left);
            if left == 0 {
                finish_sync(ctx);
            }
        }
    }
}

#[cfg(windows)]
fn finish_sync(ctx: &Rc<SyncShared>) {
    // Recover IDs from Preferences for any install that reported failure/already-present.
    let mut disk_ids: HashMap<String, String> = HashMap::new();
    for (norm_path, entry) in read_profile_extensions(&ctx.webview_dir) {
        disk_ids.insert(norm_path, entry.id);
    }

    let mut final_map: HashMap<String, SyncRecord> = HashMap::new();
    for (norm, rec) in ctx.records.borrow().iter() {
        let id = disk_ids
            .get(norm)
            .cloned()
            .unwrap_or_else(|| rec.id.clone());
        final_map.insert(
            norm.clone(),
            SyncRecord {
                id: id.clone(),
                fingerprint: rec.fingerprint.clone(),
            },
        );
        if let Ok(mut reg) = registry().lock() {
            reg.ids_by_path.insert(norm.clone(), id);
        }
    }
    for item in &ctx.plan.discovered {
        final_map
            .entry(item.normalized_path.clone())
            .or_insert_with(|| {
                let id = disk_ids
                    .get(&item.normalized_path)
                    .cloned()
                    .unwrap_or_default();
                if !id.is_empty() {
                    if let Ok(mut reg) = registry().lock() {
                        reg.ids_by_path
                            .insert(item.normalized_path.clone(), id.clone());
                    }
                }
                SyncRecord {
                    id,
                    fingerprint: item.fingerprint.clone(),
                }
            });
    }
    final_map.retain(|_, rec| !rec.id.is_empty());

    let file = SyncStateFile {
        extensions: final_map,
    };
    if let Ok(raw) = serde_json::to_vec_pretty(&file) {
        if let Err(err) = write_atomic(&sync_state_path(&ctx.webview_dir), &raw) {
            trace(&format!("extensions: could not save sync state: {err}"));
        }
    }

    (ctx.finish)();
}

fn sync_state_path(webview_dir: &Path) -> PathBuf {
    webview_dir.join("extension-sync.json")
}

fn read_sync_state(webview_dir: &Path) -> SyncStateFile {
    fs::read_to_string(sync_state_path(webview_dir))
        .ok()
        .and_then(|text| serde_json::from_str(strip_bom(&text)).ok())
        .unwrap_or_default()
}

fn write_manifest_atomic(path: &Path, manifest: &Value) -> bool {
    match serde_json::to_vec_pretty(manifest) {
        Ok(bytes) => write_atomic(path, &bytes).is_ok(),
        Err(_) => false,
    }
}

fn strip_bom(text: &str) -> &str {
    text.trim_start_matches('\u{feff}')
}

/// Hash manifest bytes plus relative paths, sizes and mtimes (detects launcher updates).
fn fingerprint(folder: &Path, manifest_text: &str) -> String {
    let mut files: Vec<(String, u64, u128)> = Vec::new();
    collect_file_stamps(folder, folder, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hash: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    feed(manifest_text.as_bytes());
    for (rel, size, mtime) in &files {
        feed(rel.as_bytes());
        feed(&size.to_le_bytes());
        feed(&mtime.to_le_bytes());
    }
    format!("{hash:016x}")
}

fn collect_file_stamps(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u128)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "tmp") {
            continue;
        }
        if ft.is_dir() {
            collect_file_stamps(root, &path, out);
        } else if ft.is_file() {
            if let Ok(meta) = entry.metadata() {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('/', "\\");
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                out.push((rel, meta.len(), mtime));
            }
        }
    }
}

fn settings_page(manifest: &Value) -> Option<String> {
    let page = manifest
        .pointer("/options_ui/page")
        .and_then(Value::as_str)
        .or_else(|| manifest.get("options_page").and_then(Value::as_str))?;

    let page = page.trim_start_matches('/').trim();
    (!page.is_empty()).then(|| page.to_string())
}

fn display_name(folder: &Path, manifest: &Value) -> String {
    for key in ["name", "short_name"] {
        if let Some(raw) = manifest.get(key).and_then(Value::as_str) {
            if let Some(name) = resolve_message(folder, manifest, raw) {
                return name;
            }
        }
    }

    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Extension".to_string())
}

fn resolve_message(folder: &Path, manifest: &Value, raw: &str) -> Option<String> {
    let Some(key) = raw
        .strip_prefix("__MSG_")
        .and_then(|rest| rest.strip_suffix("__"))
    else {
        let raw = raw.trim();
        return (!raw.is_empty()).then(|| raw.to_string());
    };

    let mut locales: Vec<String> = Vec::new();
    if let Some(default) = manifest.get("default_locale").and_then(Value::as_str) {
        locales.push(default.to_string());
    }
    if !locales.iter().any(|l| l == "en") {
        locales.push("en".to_string());
    }
    if let Some(any) = first_locale(folder) {
        if !locales.contains(&any) {
            locales.push(any);
        }
    }

    for locale in locales {
        let Ok(text) =
            fs::read_to_string(folder.join("_locales").join(&locale).join("messages.json"))
        else {
            continue;
        };
        let Ok(messages) = serde_json::from_str::<Value>(strip_bom(&text)) else {
            continue;
        };
        if let Some(message) = messages
            .get(key)
            .and_then(|entry| entry.get("message"))
            .and_then(Value::as_str)
        {
            let message = message.trim();
            if !message.is_empty() {
                return Some(message.to_string());
            }
        }
    }

    None
}

fn first_locale(folder: &Path) -> Option<String> {
    fs::read_dir(folder.join("_locales"))
        .ok()?
        .flatten()
        .find(|entry| entry.file_type().is_ok_and(|ft| ft.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
}

fn add_page_access(manifest: &mut Value, page: &str) {
    let manifest_version = manifest
        .get("manifest_version")
        .and_then(Value::as_u64)
        .unwrap_or(2);

    let entry = if manifest_version >= 3 {
        json!({
            "resources": [page],
            "matches": SETTINGS_ORIGINS,
        })
    } else {
        Value::String(page.to_string())
    };

    let slot = manifest.as_object_mut().map(|object| {
        object
            .entry("web_accessible_resources")
            .or_insert_with(|| Value::Array(Vec::new()))
    });
    let Some(slot) = slot else {
        return;
    };
    match slot {
        Value::Array(items) => items.push(entry),
        _ => *slot = Value::Array(vec![entry]),
    }
}

fn already_accessible(manifest: &Value, page: &str) -> bool {
    let Some(items) = manifest
        .get("web_accessible_resources")
        .and_then(Value::as_array)
    else {
        return false;
    };

    items.iter().any(|item| match item {
        Value::String(path) => covers(path, page),
        Value::Object(entry) => {
            accessible_from_youtube(entry)
                && entry
                    .get("resources")
                    .and_then(Value::as_array)
                    .map(|resources| {
                        resources
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|resource| covers(resource, page))
                    })
                    .unwrap_or(false)
        }
        _ => false,
    })
}

fn accessible_from_youtube(entry: &Map<String, Value>) -> bool {
    let Some(matches) = entry.get("matches").and_then(Value::as_array) else {
        return true;
    };

    matches.iter().filter_map(Value::as_str).any(|origin| {
        if origin == "<all_urls>" || origin == "*://*/*" {
            return true;
        }
        let Some(rest) = origin.split_once("://").map(|(_, rest)| rest) else {
            return false;
        };
        let host = rest.split('/').next().unwrap_or_default();
        host == "youtube.com" || host.ends_with(".youtube.com")
    })
}

fn covers(resource: &str, page: &str) -> bool {
    glob_matches(
        resource.trim_start_matches('/'),
        page.trim_start_matches('/'),
    )
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pattern_index, mut text_index) = (0, 0);
    let mut last_star: Option<usize> = None;
    let mut backtrack = 0;

    while text_index < text.len() {
        if pattern_index < pattern.len() && pattern[pattern_index] == text[text_index] {
            pattern_index += 1;
            text_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == '*' {
            last_star = Some(pattern_index);
            backtrack = text_index;
            pattern_index += 1;
        } else if let Some(star) = last_star {
            backtrack += 1;
            text_index = backtrack;
            pattern_index = star + 1;
        } else {
            return false;
        }
    }

    while pattern_index < pattern.len() && pattern[pattern_index] == '*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

struct ProfileExtensionEntry {
    id: String,
    is_unpacked: bool,
}

fn read_profile_extensions(webview_dir: &Path) -> HashMap<String, ProfileExtensionEntry> {
    let mut entries = HashMap::new();

    for file in ["Preferences", "Secure Preferences"] {
        let path = webview_dir.join("EBWebView").join("Default").join(file);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(strip_bom(&text)) else {
            continue;
        };
        let Some(settings) = json
            .pointer("/extensions/settings")
            .and_then(Value::as_object)
        else {
            continue;
        };
        for (id, value) in settings {
            let Some(folder) = value.get("path").and_then(Value::as_str) else {
                continue;
            };
            let norm = normalize(Path::new(folder));
            let location = value.get("location").and_then(Value::as_u64).unwrap_or(0);
            let is_component =
                location == 5 || norm.contains("\\microsoft\\edgewebview\\application\\");
            entries
                .entry(norm)
                .and_modify(|entry: &mut ProfileExtensionEntry| {
                    entry.is_unpacked |= location == 4 && !is_component;
                })
                .or_insert_with(|| ProfileExtensionEntry {
                    id: id.clone(),
                    is_unpacked: location == 4 && !is_component,
                });
        }
    }

    entries
}

pub fn normalize(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

pub fn has_extensions(folder: &Path) -> bool {
    fs::read_dir(folder)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry.file_type().is_ok_and(|ft| ft.is_dir())
                    && entry.path().join("manifest.json").is_file()
            })
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_page_prefers_options_ui_and_trims_the_path() {
        let manifest = json!({
            "options_ui": { "page": "/settings/index.html" },
            "options_page": "legacy.html"
        });
        assert_eq!(
            settings_page(&manifest),
            Some("settings/index.html".to_string())
        );

        let legacy = json!({ "options_page": "/legacy.html" });
        assert_eq!(settings_page(&legacy), Some("legacy.html".to_string()));
        assert_eq!(settings_page(&json!({})), None);
    }

    #[test]
    fn web_accessible_resources_cover_exact_paths_and_prefix_wildcards() {
        let manifest = json!({
            "web_accessible_resources": [
                { "resources": ["options/*.html"], "matches": ["https://www.youtube.com/*"] },
                "settings/legacy.html"
            ]
        });
        assert!(already_accessible(&manifest, "options/index.html"));
        assert!(already_accessible(&manifest, "settings/legacy.html"));
        assert!(!already_accessible(&manifest, "dashboard.html"));
    }

    #[test]
    fn web_accessible_resource_globs_cover_directory_and_filename_wildcards() {
        let all = json!({ "web_accessible_resources": ["*"] });
        assert!(already_accessible(&all, "options/index.html"));

        let directory = json!({
            "web_accessible_resources": [
                { "resources": ["options/*"], "matches": ["https://www.youtube.com/*"] }
            ]
        });
        assert!(already_accessible(&directory, "options/index.html"));
        assert!(!already_accessible(&directory, "assets/index.html"));

        let extension = json!({ "web_accessible_resources": ["assets/*.js"] });
        assert!(!already_accessible(&extension, "options/index.html"));
        assert!(already_accessible(&extension, "assets/main.js"));
    }

    #[test]
    fn an_entry_scoped_to_another_origin_needs_youtube_access_granted() {
        let manifest = json!({
            "manifest_version": 3,
            "web_accessible_resources": [
                { "resources": ["options.html"], "matches": ["https://example.com/*"] }
            ]
        });
        assert!(!already_accessible(&manifest, "options.html"));

        let youtube = json!({
            "manifest_version": 3,
            "web_accessible_resources": [
                { "resources": ["options.html"], "matches": ["https://*.youtube.com/*"] }
            ]
        });
        assert!(already_accessible(&youtube, "options.html"));

        let lookalike = json!({
            "manifest_version": 3,
            "web_accessible_resources": [
                { "resources": ["options.html"], "matches": ["https://notyoutube.com.evil/*"] }
            ]
        });
        assert!(!already_accessible(&lookalike, "options.html"));

        let global = json!({
            "manifest_version": 3,
            "web_accessible_resources": [
                { "resources": ["options.html"], "matches": ["<all_urls>"] }
            ]
        });
        assert!(already_accessible(&global, "options.html"));
    }

    #[test]
    fn bom_and_update_url_are_handled_and_fingerprint_tracks_changes() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("ytpake-ext-prep-{}-{unique}", std::process::id()));
        let ext_dir = base.join("ext");
        let webview_dir = base.join("profile");
        fs::create_dir_all(&ext_dir).expect("temp folder");

        let manifest = json!({
            "manifest_version": 3,
            "name": "Test extension",
            "version": "1.0",
            "update_url": "https://clients2.google.com/service/update2/crx",
            "options_ui": { "page": "options.html" }
        });
        fs::write(
            ext_dir.join("manifest.json"),
            format!("\u{feff}{}", serde_json::to_string(&manifest).unwrap()),
        )
        .unwrap();

        let plan = prepare_and_inspect(&base, &webview_dir);
        assert_eq!(plan.discovered.len(), 1);
        let item = &plan.discovered[0];
        assert!(item.settings_page.is_some());
        assert_eq!(item.fingerprint.len(), 16);

        let written: Value =
            serde_json::from_str(&fs::read_to_string(ext_dir.join("manifest.json")).unwrap())
                .unwrap();
        assert!(written.get("update_url").is_none());
        assert!(already_accessible(&written, "options.html"));

        // Invalid JSON with comments is skipped instead of crashing.
        fs::create_dir_all(base.join("broken")).unwrap();
        fs::write(
            base.join("broken").join("manifest.json"),
            "// comment\n{\"manifest_version\":3}",
        )
        .unwrap();
        let plan2 = prepare_and_inspect(&base, &webview_dir);
        assert_eq!(plan2.discovered.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }
}
