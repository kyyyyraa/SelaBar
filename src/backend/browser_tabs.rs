//! Open tabs of a browser window, read and switched through UI Automation.
//!
//! Works while the tabs are not on screen: browsers with a side bar (Phi, Ardia, Zen, Arc) can hide it
//! completely, and Ctrl+Tab goes to the last used tab there, not to the next one.

use crate::backend::{system, win};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTreeWalker, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId, UIA_InvokePatternId, UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_ListItemControlTypeId, UIA_NamePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId,
    UIA_TabItemControlTypeId, UIA_TreeItemControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Browsers whose tabs live in a side bar that can be hidden.
const SIDEBAR_BROWSERS: [&str; 6] = ["phi", "ardia", "zen", "zenbrowser", "arc", "dia"];
/// The page itself. Its content has list items of its own and can be huge.
const PAGE_CLASS: &str = "Chrome_RenderWidgetHostHWND";
const MAX_NODES: usize = 2500;
const MAX_DEPTH: usize = 28;

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub title: String,
    pub active: bool,
    /// Pinned tabs and bookmarks in the side bar.
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct Browser {
    pub hwnd: isize,
    pub stem: String,
}

pub fn has_sidebar(stem: &str) -> bool {
    SIDEBAR_BROWSERS.contains(&stem.to_ascii_lowercase().as_str())
}

/// The browser in front, else the one used last. Small floating windows such as a Meet call do not count.
pub fn find(hint: Option<&str>) -> Option<Browser> {
    let want = hint.map(system::normalize_browser_token).filter(|t| !t.is_empty());
    unsafe { system::enum_visible_windows_detailed() }
        .into_iter()
        .filter(|w| !w.is_floating_or_popup && system::is_browser_stem(&w.stem))
        .find(|w| want.as_ref().is_none_or(|t| w.stem.eq_ignore_ascii_case(t)))
        .map(|w| Browser { hwnd: w.hwnd, stem: w.stem.to_ascii_lowercase() })
}

/// Letters and digits only, without an unread counter like "(12) " in front.
fn plain(text: &str) -> String {
    let t = text.trim();
    let t = match t.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '+') => rest,
        _ => t,
    };
    let spaced: String = t.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Chrome appends the memory a tab uses to its name, which changes all the time.
fn without_memory(name: &str) -> &str {
    let cut = [" - Memory usage", " - Penggunaan memori"].iter().filter_map(|m| name.find(m)).min();
    name[..cut.unwrap_or(name.len())].trim()
}

/// Whether the window is showing this tab, judged by the window title. Either side can be the longer one:
/// the window adds the browser's name, the tab adds things like "Audio playing".
fn title_shows(window: &str, tab: &str) -> bool {
    let (page, window, tab) = (plain(&system::strip_browser_title_suffix(window)), plain(window), plain(tab));
    let start: String = tab.chars().take(40).collect();
    !start.is_empty() && (window.starts_with(start.trim_end()) || (page.chars().count() >= 4 && format!("{tab} ").starts_with(&format!("{page} "))))
}

/// Tabs meant by a number ("3"), a full title or words from the title.
pub fn matching(tabs: &[Tab], wanted: &str) -> Vec<usize> {
    if let Ok(n) = wanted.trim().trim_start_matches(['#', 't']).parse::<usize>() {
        return if (1..=tabs.len()).contains(&n) { vec![n - 1] } else { Vec::new() };
    }
    let want = plain(wanted);
    if want.is_empty() {
        return Vec::new();
    }
    let titles: Vec<String> = tabs.iter().map(|t| plain(&t.title)).collect();
    let pick = |f: &dyn Fn(&str) -> bool| -> Vec<usize> {
        titles.iter().enumerate().filter(|(_, t)| f(t)).map(|(i, _)| i).collect()
    };
    let same = pick(&|t| t == want);
    if !same.is_empty() {
        return same;
    }
    let phrase = pick(&|t| format!(" {t} ").contains(&format!(" {want} ")));
    if !phrase.is_empty() {
        return phrase;
    }
    pick(&|t| want.split(' ').all(|w| t.contains(w)))
}

struct Found {
    tab: Tab,
    el: IUIAutomationElement,
}

struct Reader {
    uia: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    cache: IUIAutomationCacheRequest,
}

impl Reader {
    unsafe fn new() -> windows_core::Result<Self> {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let cache = uia.CreateCacheRequest()?;
        for p in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_ClassNamePropertyId,
            UIA_IsSelectionItemPatternAvailablePropertyId,
            UIA_SelectionItemIsSelectedPropertyId,
        ] {
            cache.AddProperty(p)?;
        }
        Ok(Self { walker: uia.ControlViewWalker()?, uia, cache })
    }

    unsafe fn tabs(&self, b: &Browser) -> Vec<Found> {
        let mut out = Vec::new();
        if let Ok(root) = self.uia.ElementFromHandle(HWND(b.hwnd as *mut _)) {
            let mut left = MAX_NODES;
            self.collect(&root, has_sidebar(&b.stem), 0, &mut left, &mut out);
        }
        // Several rows can count as selected, for example one per pinned group. The title decides then.
        if out.iter().filter(|f| f.tab.active).count() != 1 {
            let window = system::window_title(b.hwnd);
            let mut seen = false;
            for f in &mut out {
                f.tab.active = !seen && title_shows(&window, &f.tab.title);
                seen |= f.tab.active;
            }
        }
        out
    }

    unsafe fn collect(&self, el: &IUIAutomationElement, rows: bool, depth: usize, left: &mut usize, out: &mut Vec<Found>) {
        let mut next = self.walker.GetFirstChildElementBuildCache(el, &self.cache).ok();
        while let Some(child) = next {
            if *left == 0 {
                return;
            }
            *left -= 1;
            let ct = child.CachedControlType().map(|c| c.0).unwrap_or(0);
            let flag = |p| child.GetCachedPropertyValue(p).ok().and_then(|v| bool::try_from(&v).ok()).unwrap_or(false);
            let is_tab = ct == UIA_TabItemControlTypeId.0;
            let is_row = rows
                && (ct == UIA_ListItemControlTypeId.0 || ct == UIA_TreeItemControlTypeId.0)
                && flag(UIA_IsSelectionItemPatternAvailablePropertyId);
            if is_tab || is_row {
                let title = child.CachedName().map(|s| s.to_string()).unwrap_or_default();
                if !title.trim().is_empty() {
                    let active = flag(UIA_SelectionItemIsSelectedPropertyId);
                    out.push(Found { tab: Tab { title: without_memory(&title).to_string(), active, pinned: is_row }, el: child.clone() });
                }
            } else if ct != UIA_DocumentControlTypeId.0
                && depth < MAX_DEPTH
                && child.CachedClassName().map(|c| c != PAGE_CLASS).unwrap_or(true)
            {
                self.collect(&child, rows, depth + 1, left, out);
            }
            next = self.walker.GetNextSiblingElementBuildCache(&child, &self.cache).ok();
        }
    }
}

fn on_uia_thread<T: Send + 'static>(work: impl FnOnce(&Reader) -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let out = Reader::new().ok().map(|r| work(&r));
        if init {
            CoUninitialize();
        }
        out
    })
    .join()
    .ok()
    .flatten()
}

/// Empty when the browser does not expose its tabs.
pub fn list(b: &Browser) -> Vec<Tab> {
    let b = b.clone();
    on_uia_thread(move |r| unsafe { r.tabs(&b) }.into_iter().map(|f| f.tab).collect()).unwrap_or_default()
}

fn wait_until(limit_ms: u64, mut ok: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if ok() {
            return true;
        }
        if start.elapsed() > Duration::from_millis(limit_ms) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// Shows tab `index` of the last listing. Fails when the tabs changed since then.
pub fn show(b: &Browser, index: usize, title: &str) -> Result<(), String> {
    let (b, title) = (b.clone(), title.to_string());
    on_uia_thread(move |r| unsafe {
        system::focus_and_restore_hwnd(b.hwnd);
        let tabs = r.tabs(&b);
        let Some(f) = tabs.get(index).filter(|f| f.tab.title == title).or_else(|| tabs.iter().find(|f| f.tab.title == title))
        else {
            return Err(format!("Tab \"{title}\" sudah tidak ada."));
        };
        if f.tab.active {
            return Ok(());
        }
        let shown = || title_shows(&system::window_title(b.hwnd), &title);
        // Selecting a row only highlights it in some side bars, so pressing it comes first there.
        let press = || {
            f.el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok_and(|p| p.Invoke().is_ok())
        };
        let select = || {
            f.el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                .is_ok_and(|p| p.Select().is_ok())
        };
        let ways: [&dyn Fn() -> bool; 2] = if has_sidebar(&b.stem) { [&press, &select] } else { [&select, &press] };
        for way in ways {
            if way() && wait_until(900, shown) {
                return Ok(());
            }
        }
        Err(format!("Tab \"{title}\" ada, tapi browsernya tidak mau pindah ke sana."))
    })
    .unwrap_or_else(|| Err("Daftar tab tidak bisa dibaca.".to_string()))
}

/// The tab after or before the current one, in the order of the tab list.
pub fn step(b: &Browser, forward: bool) -> Result<String, String> {
    let tabs = list(b);
    let n = tabs.len();
    let at = tabs.iter().position(|t| t.active).ok_or("Tab yang aktif tidak diketahui.")?;
    if n < 2 {
        return Err("Hanya ada satu tab.".to_string());
    }
    let to = if forward { (at + 1) % n } else { (at + n - 1) % n };
    show(b, to, &tabs[to].title)?;
    Ok(tabs[to].title.clone())
}

/// Closes the given tab and leaves the others alone.
pub fn close(b: &Browser, index: usize, title: &str) -> Result<(), String> {
    let same = |tabs: &[Tab]| tabs.iter().filter(|t| t.title == title).count();
    let before = list(b);
    show(b, index, title)?;
    if unsafe { GetForegroundWindow() }.0 as isize != b.hwnd || !title_shows(&system::window_title(b.hwnd), title) {
        return Err(format!("Tab \"{title}\" tidak ada di depan, jadi tidak ditutup."));
    }
    win::send_keys("ctrl+w")?;
    let gone = wait_until(1500, || {
        let now = list(b);
        same(&now) < same(&before) || !title_shows(&system::window_title(b.hwnd), title)
    });
    if gone { Ok(()) } else { Err(format!("Tab \"{title}\" belum tertutup. Mungkin halamannya meminta konfirmasi.")) }
}

/// What the model gets to read: numbered, the current tab marked.
pub fn listing(tabs: &[Tab]) -> String {
    let line = |(i, t): (usize, &Tab)| {
        let title: String = t.title.chars().take(90).collect();
        let mark = match (t.active, t.pinned) {
            (true, _) => " (sedang dibuka)",
            (false, true) => " (disematkan)",
            _ => "",
        };
        format!("{}. {title}{mark}", i + 1)
    };
    tabs.iter().enumerate().take(80).map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(titles: &[&str]) -> Vec<Tab> {
        titles.iter().map(|t| Tab { title: t.to_string(), active: false, pinned: false }).collect()
    }

    #[test]
    fn a_tab_is_found_by_number_title_or_words() {
        let t = tabs(&["Home | LMS", "(648) Billie Eilish - BIRDS OF A FEATHER", "Releases · phibrowser/phibrowser-win · GitHub", "Pull requests · GitHub"]);
        assert_eq!(matching(&t, "2"), [1]);
        assert_eq!(matching(&t, "9"), [] as [usize; 0]);
        assert_eq!(matching(&t, "lms"), [0]);
        assert_eq!(matching(&t, "birds feather"), [1]);
        assert_eq!(matching(&t, "github"), [2, 3], "a vague name must not pick one at random");
        assert_eq!(matching(&t, "github releases"), [2]);
        assert_eq!(matching(&t, "Pull requests · GitHub"), [3]);
        assert_eq!(matching(&t, "youtube"), [] as [usize; 0]);
        assert_eq!(matching(&t, "  "), [] as [usize; 0]);
    }

    #[test]
    fn the_window_title_tells_which_tab_is_shown() {
        assert!(title_shows("Download · Herdr", "Download · Herdr"));
        assert!(title_shows("(649) Billie Eilish - YouTube - Google Chrome", "(648) Billie Eilish - YouTube"));
        assert!(title_shows("Uji Mangga - Google Chrome", "Uji Mangga - Audio playing"));
        assert!(!title_shows("Uji Mang - Google Chrome", "Uji Mangga"));
        assert_eq!(without_memory("Uji Mangga - Memory usage - 16.9 MB"), "Uji Mangga");
        assert_eq!(without_memory("Memory usage explained"), "Memory usage explained");
        assert!(!title_shows("Firebase | Google", "Download · Herdr"));
        assert!(!title_shows("Meet - abc", ""));
    }

    #[test]
    fn the_listing_marks_the_open_tab() {
        let mut t = tabs(&["A", "B", "C"]);
        t[1].active = true;
        t[2].pinned = true;
        assert_eq!(listing(&t), "1. A\n2. B (sedang dibuka)\n3. C (disematkan)");
    }

    /// Switches and closes tabs in a browser started for this, with an empty profile. The user's own
    /// browser is not touched. `SELABAR_TEST_BROWSER=<exe>`, run it while nobody uses the computer.
    #[test]
    #[ignore]
    fn live_tabs_switch_and_close_in_a_separate_browser() {
        let exe = std::path::PathBuf::from(std::env::var("SELABAR_TEST_BROWSER").expect("SELABAR_TEST_BROWSER"));
        let stem = exe.file_stem().unwrap().to_string_lossy().to_lowercase();
        let dir = std::env::temp_dir().join(format!("selabar-tab-{stem}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("profil")).unwrap();
        let names = ["Uji Apel", "Uji Mangga", "Uji Jeruk"];
        let pages: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let p = dir.join(format!("{i}.html"));
                std::fs::write(&p, format!("<title>{n}</title><h1>{n}</h1>")).unwrap();
                format!("file:///{}", p.to_string_lossy().replace('\\', "/"))
            })
            .collect();
        let windows = || unsafe { system::enum_visible_windows_detailed() }.into_iter().filter(|w| w.stem.eq_ignore_ascii_case(&stem));
        let before: Vec<isize> = windows().map(|w| w.hwnd).collect();
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        let profile = dir.join("profil");
        let mut cmd = std::process::Command::new(&exe);
        if matches!(stem.as_str(), "zen" | "firefox") {
            // No welcome page in front of the test tabs.
            std::fs::write(profile.join("user.js"), "user_pref('zen.welcome-screen.seen', true);\nuser_pref('browser.aboutwelcome.enabled', false);\nuser_pref('browser.shell.checkDefaultBrowser', false);\nuser_pref('startup.homepage_welcome_url', '');\nuser_pref('browser.startup.homepage_override.mstone', 'ignore');\nuser_pref('trailhead.firstrun.didSeeAboutWelcome', true);\nuser_pref('datareporting.policy.dataSubmissionPolicyBypassNotification', true);\n").unwrap();
            cmd.args(["-no-remote", "-profile"]).arg(&profile);
        } else {
            cmd.arg(format!("--user-data-dir={}", profile.display())).args(["--no-first-run", "--no-default-browser-check"]);
        }
        let mut child = cmd.args(&pages).spawn().unwrap();
        let result = std::panic::catch_unwind(|| {
            let mut hwnd = 0;
            assert!(wait_until(45_000, || {
                hwnd = windows().find(|w| !before.contains(&w.hwnd) && !w.is_floating_or_popup).map_or(0, |w| w.hwnd);
                hwnd != 0
            }), "jendela uji tidak muncul, yang ada: {:?}", unsafe { system::enum_visible_windows_detailed() }
                .into_iter()
                .filter(|w| !before.contains(&w.hwnd))
                .map(|w| (w.stem, w.class_name, w.title, w.width, w.height))
                .collect::<Vec<_>>());
            let b = Browser { hwnd, stem: stem.clone() };
            let ours = |tabs: &[Tab]| tabs.iter().filter(|t| names.contains(&t.title.as_str())).count();
            let all_there = wait_until(15_000, || ours(&list(&b)) == 3);
            let tabs = list(&b);
            println!("{stem}: {}\n{}", system::window_title(hwnd), listing(&tabs));
            assert!(all_there, "tab uji tidak terbaca");
            for name in ["Uji Apel", "Uji Jeruk", "Uji Mangga"] {
                let tabs = list(&b);
                let hit = matching(&tabs, name);
                let t = Instant::now();
                show(&b, hit[0], &tabs[hit[0]].title).unwrap();
                println!("pindah ke {name}: {} ms", t.elapsed().as_millis());
                assert!(title_shows(&system::window_title(hwnd), name));
                let now = list(&b);
                assert_eq!(now.iter().find(|t| t.active).map(|t| t.title.as_str()), Some(name));
            }
            let at = list(&b).iter().position(|t| t.active).unwrap();
            let next = step(&b, true).unwrap();
            assert_eq!(list(&b).iter().position(|t| t.active), Some((at + 1) % list(&b).len()), "{next}");
            step(&b, false).unwrap();
            assert_eq!(list(&b).iter().position(|t| t.active), Some(at));
            let tabs = list(&b);
            let hit = matching(&tabs, "jeruk")[0];
            close(&b, hit, "Uji Jeruk").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            let left = list(&b);
            assert!(matching(&left, "jeruk").is_empty() && ours(&left) == 2, "{}", listing(&left));
        });
        // Only the process started above and its children.
        let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).output();
        let _ = child.wait();
        // Firefox hands over to a second process, so whatever still uses the test profile goes too.
        let mine = format!("Get-CimInstance Win32_Process | Where-Object {{ $_.Name -eq '{}' -and $_.CommandLine -like '*{}*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
            exe.file_name().unwrap().to_string_lossy(), dir.file_name().unwrap().to_string_lossy());
        let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &mine]).output();
        system::focus_and_restore_hwnd(front);
        std::thread::sleep(Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(windows().all(|w| before.contains(&w.hwnd)), "jendela uji masih terbuka");
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }

    /// Only counts the tabs of the browser that is open now. Changes nothing and prints no titles.
    #[test]
    #[ignore]
    fn live_tabs_count() {
        let b = find(None).expect("tidak ada browser terbuka");
        for _ in 0..3 {
            let t = Instant::now();
            let tabs = list(&b);
            println!(
                "{} tab={} disematkan={} aktif={:?} {} ms",
                b.stem, tabs.len(), tabs.iter().filter(|t| t.pinned).count(),
                tabs.iter().position(|t| t.active), t.elapsed().as_millis()
            );
        }
    }
}
