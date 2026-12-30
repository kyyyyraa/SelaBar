//! Short working notes per app, given to the model once when that app is in front.
//!
//! Default shortcuts only. They save the model from hunting for icons and guessing.

pub struct AppGuide {
    pub name: &'static str,
    stems: &'static [&'static str],
    /// For web apps: text in the window title, only checked for browsers.
    titles: &'static [&'static str],
    pub tips: &'static str,
}

const GUIDES: &[AppGuide] = &[
    AppGuide {
        name: "Photoshop",
        stems: &["photoshop"],
        titles: &["photopea"],
        tips: "alat: v pindah, b kuas, e penghapus, t teks, c crop, m seleksi kotak, l laso, w seleksi objek, i pipet, s stempel. [ dan ] ukuran kuas. ctrl+t ubah ukuran/putar (enter untuk selesai), ctrl+j gandakan layer, ctrl+shift+n layer baru, ctrl+d lepas seleksi, ctrl+shift+i balik seleksi, ctrl+0 pas layar, ctrl+shift+alt+w ekspor. Pilih layer yang benar di panel Layers sebelum mengedit; ketik di layer teks, lalu ctrl+enter.",
    },
    AppGuide {
        name: "Illustrator",
        stems: &["illustrator"],
        titles: &[],
        tips: "v pilih, a pilih titik, p pena, t teks, m kotak, l elips. ctrl+g grup, ctrl+shift+g lepas grup, ctrl+d ulangi transformasi, ctrl+shift+o teks jadi outline, ctrl+0 pas layar. Shift saat drag menjaga proporsi.",
    },
    AppGuide {
        name: "Premiere Pro",
        stems: &["adobe premiere pro", "adobe premiere pro beta"],
        titles: &[],
        tips: "klik panel Timeline dulu supaya shortcut masuk ke sana. space putar, up/down pindah ke sambungan klip, left/right geser 1 frame. ctrl+k potong di playhead, q dan w buang bagian kiri/kanan playhead, c silet, v pilih. delete hapus klip (sisa celah), shift+delete hapus dan rapatkan. ctrl+d transisi video, ctrl+i impor, ctrl+m ekspor, = dan - zoom timeline, \\ pas timeline.",
    },
    AppGuide {
        name: "After Effects",
        stems: &["afterfx"],
        titles: &[],
        tips: "pilih layer lalu: p posisi, s skala, r rotasi, t opasitas, a titik jangkar, u tampilkan keyframe. ctrl+shift+d belah layer, alt+[ dan alt+] potong awal/akhir di playhead, ctrl+k setelan komposisi, ctrl+m masuk antrean render, space pratinjau.",
    },
    AppGuide {
        name: "DaVinci Resolve",
        stems: &["resolve"],
        titles: &[],
        tips: "halaman: shift+4 Edit, shift+5 Fusion, shift+6 Color, shift+7 Fairlight, shift+8 Deliver. ctrl+b potong di playhead, a pilih, b silet, backspace hapus (sisa celah), delete hapus dan rapatkan, ctrl+t transisi, space putar, up/down pindah sambungan. Ekspor lewat halaman Deliver.",
    },
    AppGuide {
        name: "CapCut",
        stems: &["capcut", "jianyingpro"],
        titles: &["capcut"],
        tips: "klik klip di timeline dulu. ctrl+b belah di playhead, q buang kiri, w buang kanan, delete hapus klip, space putar, ctrl+e ekspor. Seret media dari panel kiri ke timeline dengan action=drag; seret tepi klip untuk memendekkan. Beberapa media: pilih semua dulu lalu seret sekali. Media yang sudah dipakai biasanya bertanda Added di panel media: itu buktinya, bukan lebar klipnya. Klip beberapa detik di samping klip belasan menit terlihat setipis garis; ctrl+= memperbesar timeline, ctrl+- memperkecil. Hapus proyek di halaman Home: klik kanan nama proyeknya lalu pilih itemnya di menu; proyek terhapus kalau namanya hilang dari daftar. Text to speech dan alat AI membuka jendela sendiri: action=back menutupnya.",
    },
    AppGuide {
        name: "Figma",
        stems: &["figma"],
        titles: &["figma"],
        tips: "v pilih, f frame, r kotak, o elips, l garis, t teks, p pena. enter masuk/edit teks, esc keluar. ctrl+d gandakan, ctrl+g grup, ctrl+shift+g lepas grup, shift+a auto layout, ctrl+alt+k komponen, ctrl+shift+e ekspor, shift+1 pas semua, shift+2 pas pilihan. Zoom kanvas: scroll dengan modifiers=ctrl.",
    },
    AppGuide {
        name: "Canva",
        stems: &["canva"],
        titles: &["canva"],
        tips: "t teks, r kotak, c lingkaran, l garis. Klik ganda untuk mengedit teks, esc untuk selesai. ctrl+d gandakan, ctrl+g grup, delete hapus. Unduh lewat tombol Share/Bagikan di kanan atas.",
    },
    AppGuide {
        name: "Word",
        stems: &["winword"],
        titles: &[],
        tips: "pilih teks dulu, baru format: double_click satu kata, triple_click satu paragraf, shift+panah atau ctrl+shift+panah menambah pilihan. ctrl+b/i/u, ctrl+l/e/r/j perataan, ctrl+alt+1..3 judul, ctrl+shift+n normal, ctrl+1/5/2 spasi baris, ctrl+h ganti teks, ctrl+enter halaman baru, f12 simpan sebagai. ctrl+end ke akhir dokumen.",
    },
    AppGuide {
        name: "Excel",
        stems: &["excel"],
        titles: &[],
        tips: "klik sel lalu ketik langsung (isi lama tertimpa), enter turun, tab ke kanan, f2 edit isi, esc batal. Banyak sel: type teks dengan tab antar kolom dan baris baru antar baris. ctrl+g lalu alamat untuk lompat, ctrl+shift+panah pilih sampai ujung, ctrl+1 format sel, ctrl+shift+l filter, ctrl+t tabel, ctrl+d isi ke bawah, alt+= jumlah otomatis, ctrl+pagedown sheet berikutnya. Rumus diawali =.",
    },
    AppGuide {
        name: "PowerPoint",
        stems: &["powerpnt"],
        titles: &[],
        tips: "ctrl+m slide baru, ctrl+d gandakan, klik kotak teks untuk mengetik, esc sekali untuk memilih kotaknya, tab pindah objek, panah menggeser objek, ctrl+g grup, ctrl+] dan ctrl+[ ukuran huruf, f5 mulai, f12 simpan sebagai.",
    },
    AppGuide {
        name: "Google Docs",
        stems: &[],
        titles: &["google docs", "google dokumen"],
        tips: "alt+/ mencari menu apa pun. ctrl+alt+1..3 judul, ctrl+alt+0 normal, ctrl+shift+l/e/r/j perataan, ctrl+shift+7 daftar nomor, ctrl+shift+8 daftar poin, ctrl+k tautan, ctrl+h ganti teks, ctrl+enter halaman baru. Tersimpan otomatis.",
    },
    AppGuide {
        name: "Google Sheets",
        stems: &[],
        titles: &["google sheets", "google spreadsheet"],
        tips: "klik sel lalu ketik langsung, enter turun, tab ke kanan, f2 edit isi. alt+/ mencari menu apa pun. ctrl+shift+v tempel nilai saja, ctrl+d isi ke bawah, ctrl+shift+panah pilih sampai ujung. Tersimpan otomatis.",
    },
    AppGuide {
        name: "Google Slides",
        stems: &[],
        titles: &["google slides", "google slide"],
        tips: "ctrl+m slide baru, ctrl+d gandakan, alt+/ mencari menu apa pun, esc sekali untuk memilih kotaknya, ctrl+alt+g grup. Tersimpan otomatis.",
    },
    AppGuide {
        name: "editor kode",
        stems: CODE_EDITORS,
        titles: &[],
        tips: "ctrl+p buka file, ctrl+shift+p semua perintah, ctrl+g ke baris, ctrl+f cari, ctrl+h ganti, ctrl+shift+f cari di proyek, ctrl+d pilih kemunculan berikutnya, ctrl+/ komentar, alt+up/down geser baris, ctrl+shift+k hapus baris, f2 ganti nama simbol, shift+alt+f rapikan, ctrl+s simpan.",
    },
    AppGuide {
        name: "Blender",
        stems: &["blender"],
        titles: &[],
        tips: "arahkan kursor ke viewport 3D dulu (action=hover), shortcut mengikuti panel di bawah kursor. g pindah, r putar, s skala, lalu x/y/z untuk sumbu, ketik angka, enter. tab mode edit, shift+a tambah objek, shift+d gandakan, e extrude, x hapus, ctrl+a terapkan, n panel samping, f3 cari perintah, f12 render.",
    },
    AppGuide {
        name: "GIMP",
        stems: &["gimp", "gimp-2.10", "gimp-3", "gimp-3.0"],
        titles: &[],
        tips: "/ mencari perintah apa pun. p kuas, r seleksi kotak, m pindah, t teks, shift+c crop, shift+s skala, ctrl+shift+a lepas seleksi, ctrl+shift+e ekspor ke PNG/JPG (ctrl+s hanya menyimpan .xcf).",
    },
    AppGuide {
        name: "Audacity",
        stems: &["audacity"],
        titles: &[],
        tips: "seret di gelombang suara untuk memilih, ctrl+i belah, ctrl+k hapus dan rapatkan, ctrl+a pilih semua, space putar, ctrl+shift+e ekspor. Efek ada di menu Effect.",
    },
    AppGuide {
        name: "File Explorer",
        stems: &["explorer"],
        titles: &[],
        tips: "ctrl+l alamat folder, ctrl+f cari, f2 ganti nama, ctrl+shift+n folder baru, alt+up naik satu folder, alt+enter properti, click dengan modifiers=ctrl memilih beberapa file, shift untuk rentang.",
    },
];

const CODE_EDITORS: &[&str] = &["code", "code - insiders", "cursor", "windsurf", "vscodium", "antigravity"];

const OTHER_CODE_EDITORS: &[&str] = &[
    "devenv", "idea64", "pycharm64", "webstorm64", "rustrover64", "clion64", "studio64", "rider64",
    "goland64", "phpstorm64", "sublime_text", "zed", "notepad++",
];

/// How the browsers with a side bar work. Their tabs are easy to miss: the bar can be hidden.
const SIDEBAR_TIPS: &str = "Tab ada di sidebar KIRI, bukan di atas. Sidebar tidak kelihatan = mode ringkas, tab-tabnya tetap ada. Melihat, pindah, menambah, atau menutup tab: pakai browser_tab, tidak perlu memunculkan sidebar. Kalau sidebar memang perlu dilihat: action=hover norm_x=0 norm_y=500 memunculkannya sebentar. ctrl+t membuka kotak cari di TENGAH layar dan halaman lama tetap terlihat di belakangnya: itu normal, ketik lalu enter, baru tabnya jadi. ctrl+tab pindah ke tab yang TERAKHIR DIPAKAI, ditekan lagi balik ke tab semula, jadi jangan dipakai untuk mencari tab.";

const BROWSER_GUIDES: &[AppGuide] = &[
    AppGuide { name: "Phi Browser", stems: &["phi"], titles: &[], tips: "ctrl+s menampilkan atau menyembunyikan sidebar secara permanen." },
    AppGuide {
        name: "Ardia",
        stems: &["ardia"],
        titles: &[],
        tips: "ctrl+s menampilkan atau menyembunyikan sidebar secara permanen, ctrl+shift+a mencari di antara tab yang terbuka, ctrl+pagedown dan ctrl+pageup tab berikutnya dan sebelumnya, ctrl+1 sampai ctrl+8 langsung ke tab nomor itu.",
    },
    AppGuide { name: "Arc", stems: &["arc"], titles: &[], tips: "ctrl+s menampilkan atau menyembunyikan sidebar secara permanen." },
    AppGuide { name: "Dia", stems: &["dia"], titles: &[], tips: "" },
    AppGuide { name: "Zen Browser", stems: &["zen", "zenbrowser"], titles: &[], tips: "ctrl+s di sini menyimpan halaman, bukan sidebar." },
];

/// How the browser itself works, separate from the notes on the web app shown in it.
pub fn browser_guide(stem: &str) -> Option<(&'static str, String)> {
    let stem = stem.to_ascii_lowercase();
    let g = BROWSER_GUIDES.iter().find(|g| g.stems.contains(&stem.as_str()))?;
    Some((g.name, format!("{SIDEBAR_TIPS} {}", g.tips).trim().to_string()))
}

pub fn is_code_editor(stem: &str) -> bool {
    let s = stem.to_ascii_lowercase();
    CODE_EDITORS.contains(&s.as_str()) || OTHER_CODE_EDITORS.contains(&s.as_str())
}

pub fn guide_for(stem: &str, title: &str) -> Option<&'static AppGuide> {
    let stem = stem.to_ascii_lowercase();
    if crate::backend::system::is_browser_stem(&stem) {
        let title = title.to_lowercase();
        return GUIDES.iter().find(|g| g.titles.iter().any(|t| title.contains(t)));
    }
    GUIDES.iter().find(|g| g.stems.contains(&stem.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::input;

    fn name(stem: &str, title: &str) -> Option<&'static str> {
        guide_for(stem, title).map(|g| g.name)
    }

    #[test]
    fn browsers_with_a_side_bar_come_with_their_own_notes() {
        let phi = browser_guide("Phi").unwrap();
        assert_eq!(phi.0, "Phi Browser");
        assert!(phi.1.contains("browser_tab") && phi.1.contains("ctrl+s menampilkan"));
        assert!(!browser_guide("zen").unwrap().1.contains("ctrl+s menampilkan"), "saves the page there");
        assert!(browser_guide("chrome").is_none(), "tabs on top need no explanation");
        for g in BROWSER_GUIDES {
            assert!(g.stems.iter().all(|s| crate::backend::browser_tabs::has_sidebar(s)), "{}", g.name);
        }
    }

    #[test]
    fn apps_are_recognised_by_process_and_web_apps_by_title() {
        assert_eq!(name("Photoshop", "a.psd @ 100%"), Some("Photoshop"));
        assert_eq!(name("Adobe Premiere Pro", ""), Some("Premiere Pro"));
        assert_eq!(name("Code", "main.rs"), Some("editor kode"));
        assert_eq!(name("chrome", "Desain – Figma - Google Chrome"), Some("Figma"));
        assert_eq!(name("phi", "Anggaran - Google Sheets"), Some("Google Sheets"));
        assert_eq!(name("chrome", "YouTube"), None);
        // A document named after an app must not switch the notes.
        assert_eq!(name("winword", "Tutorial Figma.docx"), Some("Word"));
        assert_eq!(name("kalkulator", "Figma"), None);
    }

    #[test]
    fn every_shortcut_in_the_notes_can_be_sent() {
        for g in GUIDES {
            for word in g.tips.split([' ', ',', ':', '(', ')', ';']).map(|w| w.trim_end_matches('.')) {
                if !word.contains('+') || word.contains("panah") || word.contains('/') && word != "ctrl+/" && word != "alt+/" {
                    continue;
                }
                let key = word.split("..").next().unwrap_or(word);
                assert!(input::parse_chord(key).is_ok(), "{}: {word}", g.name);
            }
        }
    }

    #[test]
    fn code_editors_are_known() {
        assert!(is_code_editor("Code") && is_code_editor("antigravity") && is_code_editor("pycharm64"));
        assert!(!is_code_editor("winword"));
    }
}
