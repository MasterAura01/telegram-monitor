// Kompyuter yonganda va qulfdan ochilganda Telegramga xabar + skrinshot yuboradi.
// Telegram bot orqali kompyuterni masofadan boshqarish mumkin.

use std::{sync::Mutex, thread, time::Duration};

// ====== SOZLAMALAR ======
const BOT_TOKEN: &str = "BU_YERGA_BOT_TOKEN";
const CHAT_ID: &str = "BU_YERGA_CHAT_ID";
// ========================

// Dastur holati
struct State {
    file_path: String,
    file_entries: Vec<String>,
    file_is_dir: Vec<bool>,
    waiting_rename: bool,
    display_name: String,
}

static LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STATE: Mutex<State> = Mutex::new(State {
    file_path: String::new(),
    file_entries: Vec::new(),
    file_is_dir: Vec::new(),
    waiting_rename: false,
    display_name: String::new(),
});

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
        "{event}\n💻 Kompyuter: {}\n👤 Foydalanuvchi: {}\n🕒 Vaqt: {now}",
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
    format!("https://api.telegram.org/bot{BOT_TOKEN}/{method}")
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

// ==================== SKRINSHOT ====================

#[cfg(windows)]
fn screenshot() -> Option<Vec<u8>> {
    use xcap::image::{codecs::jpeg::JpegEncoder, DynamicImage};
    let monitors = xcap::Monitor::all().ok()?;
    let mon = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())?;
    let img = DynamicImage::ImageRgba8(mon.capture_image().ok()?).to_rgb8();
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 80)
        .encode_image(&img)
        .ok()?;
    Some(buf)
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
    use xcap::image::{codecs::jpeg::JpegEncoder, RgbImage};

    let index = CameraIndex::Index(0);
    let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut cam = Camera::new(index, req).ok()?;
    cam.open_stream().ok()?;
    thread::sleep(Duration::from_millis(500)); // kamera isishi uchun
    let frame = cam.frame().ok()?;
    let res = frame.resolution();
    let decoded = frame.decode_image::<RgbFormat>().ok()?;
    let raw = decoded.into_raw();
    let _ = cam.stop_stream();

    let img = RgbImage::from_raw(res.width_x, res.height_y, raw)?;
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 80)
        .encode_image(&img)
        .ok()?;
    Some(buf)
}

#[cfg(not(windows))]
fn webcam_capture() -> Option<Vec<u8>> {
    None
}

// ==================== TELEGRAM YORDAMCHILAR ====================

fn send_msg(text: &str) {
    let _ = http()
        .post(api("sendMessage"))
        .form(&[("chat_id", CHAT_ID), ("text", text), ("parse_mode", "HTML")])
        .send();
}

fn send_msg_with_kb(text: &str, kb: &serde_json::Value) {
    let _ = http()
        .post(api("sendMessage"))
        .form(&[
            ("chat_id", CHAT_ID),
            ("text", text),
            ("parse_mode", "HTML"),
            ("reply_markup", &kb.to_string()),
        ])
        .send();
}

fn send_photo_msg(caption: &str, photo: Vec<u8>) {
    let part = reqwest::blocking::multipart::Part::bytes(photo)
        .file_name("screen.jpg")
        .mime_str("image/jpeg")
        .unwrap();
    let form = reqwest::blocking::multipart::Form::new()
        .text("chat_id", CHAT_ID.to_string())
        .text("caption", caption.to_string())
        .part("photo", part);
    let _ = http().post(api("sendPhoto")).multipart(form).send();
}

fn send_photo_with_kb(caption: &str, photo: Vec<u8>, kb: &serde_json::Value) {
    let part = reqwest::blocking::multipart::Part::bytes(photo)
        .file_name("screen.jpg")
        .mime_str("image/jpeg")
        .unwrap();
    let form = reqwest::blocking::multipart::Form::new()
        .text("chat_id", CHAT_ID.to_string())
        .text("caption", caption.to_string())
        .text("reply_markup", kb.to_string())
        .part("photo", part);
    let _ = http().post(api("sendPhoto")).multipart(form).send();
}

fn send_menu() {
    let kb = serde_json::json!({"inline_keyboard": [
        [{"text": "📸 Screenshot", "callback_data": "ss"},
         {"text": "📹 Webcam", "callback_data": "wc"}],
        [{"text": "⚙️ Status", "callback_data": "st"},
         {"text": "📁 Fayllar", "callback_data": "fl"}],
        [{"text": "📄 Loglar", "callback_data": "lg"},
         {"text": "💻 Terminal", "callback_data": "tm"}],
        [{"text": "💻 Remote Desktop", "callback_data": "rd"}],
        [{"text": "🔒 Qulflash", "callback_data": "lk"},
         {"text": "🔄 Restart (30s)", "callback_data": "rs"}],
        [{"text": "⏹ O'chirish (30s)", "callback_data": "sd"},
         {"text": "🔴 Kill", "callback_data": "kl"}],
        [{"text": "✅ Bekor qilish", "callback_data": "ca"}],
        [{"text": "✏️ Qayta nomlash", "callback_data": "rn"},
         {"text": "🗑 Uninstall", "callback_data": "un"}],
        [{"text": "⬅️ Orqaga", "callback_data": "bk"}]
    ]});
    let text = format!(
        "💻 <b>Menyu:</b>\n\n📍 {}\n👤 {}",
        display_name(),
        user_name()
    );
    send_msg_with_kb(&text, &kb);
}

fn answer_cb(id: &str, text: &str) {
    let _ = http()
        .post(api("answerCallbackQuery"))
        .form(&[("callback_query_id", id), ("text", text)])
        .send();
}

// ==================== XABAR YUBORISH (RETRY BILAN) ====================

fn send_notify(event: &str) {
    thread::sleep(Duration::from_secs(3));
    let text = build_text(event);
    let photo = screenshot();
    log_event(event);

    for _ in 0..30 {
        let ok = match &photo {
            Some(bytes) => {
                let part = reqwest::blocking::multipart::Part::bytes(bytes.clone())
                    .file_name("screen.jpg")
                    .mime_str("image/jpeg")
                    .unwrap();
                let form = reqwest::blocking::multipart::Form::new()
                    .text("chat_id", CHAT_ID.to_string())
                    .text("caption", text.clone())
                    .part("photo", part);
                http().post(api("sendPhoto")).multipart(form).send()
            }
            None => http()
                .post(api("sendMessage"))
                .form(&[("chat_id", CHAT_ID), ("text", text.as_str())])
                .send(),
        };
        if matches!(ok, Ok(r) if r.status().is_success()) {
            return;
        }
        thread::sleep(Duration::from_secs(10));
    }
}

fn send_notify_async(event: &'static str) {
    thread::spawn(move || send_notify(event));
}

// ==================== FAYLLAR (FAYL BRAUZERI) ====================

fn handle_files(path: &str) {
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => {
            send_msg(&format!("❌ {}", e));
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

    // Holatni saqlash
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

    // Xabar matni
    let mut text = format!("📁 <b>{}</b>\n\n", html_escape(path));
    for (name, size) in &files {
        let sz = if *size > 1_048_576 {
            format!("{:.1} MB", *size as f64 / 1_048_576.0)
        } else if *size > 1024 {
            format!("{:.1} KB", *size as f64 / 1024.0)
        } else {
            format!("{} B", size)
        };
        text.push_str(&format!("📄 {} <i>({})</i>\n", html_escape(name), sz));
    }
    if dirs.is_empty() && files.is_empty() {
        text.push_str("<i>(bo'sh papka)</i>");
    }

    // Inline keyboard
    let mut kb_rows: Vec<serde_json::Value> = Vec::new();
    let mut row = Vec::new();
    for (i, name) in dirs.iter().enumerate() {
        let short = if name.chars().count() > 18 {
            format!("{}…", name.chars().take(17).collect::<String>())
        } else {
            name.clone()
        };
        row.push(serde_json::json!({"text": format!("📁 {short}"), "callback_data": format!("fd:{i}")}));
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
    kb_rows.push(serde_json::json!([{"text": "⬆️ Yuqoriga", "callback_data": "fu"}]));
    kb_rows.push(serde_json::json!([{"text": "⬅️ Menyuga", "callback_data": "fm"}]));

    let kb = serde_json::json!({"inline_keyboard": kb_rows});
    send_msg_with_kb(&text, &kb);
}

// ==================== STATUS ====================

#[cfg(windows)]
fn handle_status() {
    let text = format!(
        "⚙️ <b>Status:</b>\n\n\
         💻 Kompyuter: {}\n\
         👤 Foydalanuvchi: {}\n\
         🕒 Vaqt: {}\n\
         🟢 Holat: Onlayn\n\
         🦀 Rust dasturi",
        display_name(),
        user_name(),
        chrono::Local::now().format("%d.%m.%Y %H:%M:%S")
    );
    send_msg(&text);
}

#[cfg(not(windows))]
fn handle_status() {
    send_msg("⚙️ Status faqat Windowsda ishlaydi");
}

// ==================== TERMINAL ====================

#[cfg(windows)]
fn handle_terminal(cmd: &str) {
    let output = std::process::Command::new("cmd")
        .args(["/C", cmd])
        .output();

    match output {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            let stderr = String::from_utf8_lossy(&o.stderr);
            let mut result = String::new();
            if !stdout.is_empty() {
                result.push_str(&stdout);
            }
            if !stderr.is_empty() {
                if !result.is_empty() {
                    result.push('\n');
                }
                result.push_str(&stderr);
            }
            if result.trim().is_empty() {
                send_msg("✅ Buyruq bajarildi (chiqish yo'q)");
            } else {
                if result.len() > 4000 {
                    result.truncate(4000);
                    result.push_str("\n...");
                }
                send_msg(&format!("<pre>{}</pre>", html_escape(&result)));
            }
        }
        Err(e) => {
            send_msg(&format!("❌ Xato: {e}"));
        }
    }
}

#[cfg(not(windows))]
fn handle_terminal(_cmd: &str) {
    send_msg("💻 Terminal faqat Windowsda ishlaydi");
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
    send_msg("⬇️ RustDesk <b>winget</b> orqali o'rnatilmoqda...");
    let status = std::process::Command::new("winget")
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
            // winget ishlamasa, PowerShell bilan yuklab olish
            send_msg("⬇️ Bevosita yuklab olinmoqda...");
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
            let r = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &ps])
                .status();
            matches!(r, Ok(s) if s.success()) && std::path::Path::new(&exe).exists()
        }
    }
}

#[cfg(windows)]
fn get_rustdesk_id(exe_path: &str) -> Option<String> {
    // CLI orqali
    let output = std::process::Command::new(exe_path)
        .arg("--get-id")
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !id.is_empty() {
        return Some(id);
    }
    // Config fayldan o'qish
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
fn handle_rustdesk() {
    send_msg("💻 <b>RustDesk</b> tekshirilmoqda...");

    let exe_path = match find_rustdesk() {
        Some(p) => p,
        None => {
            if !install_rustdesk() {
                send_msg("❌ RustDesk o'rnatib bo'lmadi.\n\nQo'lda o'rnating: https://rustdesk.com/");
                return;
            }
            match find_rustdesk() {
                Some(p) => p,
                None => {
                    send_msg("❌ RustDesk topilmadi");
                    return;
                }
            }
        }
    };

    // RustDesk ni ishga tushirish
    let _ = std::process::Command::new(&exe_path).spawn();
    thread::sleep(Duration::from_secs(4));

    // ID va parolni olish
    let id = get_rustdesk_id(&exe_path).unwrap_or_else(|| "topilmadi".into());
    let pass = get_rustdesk_password().unwrap_or_else(|| "topilmadi".into());

    let kb = serde_json::json!({"inline_keyboard": [
        [{"text": "🔄 Yangilash", "callback_data": "rr"}],
        [{"text": "⬅️ Menyuga", "callback_data": "fm"}]
    ]});

    let text = format!(
        "💻 <b>RustDesk Remote Desktop</b>\n\n\
         🆔 ID: <code>{id}</code>\n\
         🔑 Parol: <code>{pass}</code>\n\n\
         📱 RustDesk ni telefoningizga o'rnating va\n\
         shu ID va parol bilan ulaning.\n\n\
         📥 https://rustdesk.com/"
    );
    send_msg_with_kb(&text, &kb);
}

#[cfg(not(windows))]
fn handle_rustdesk() {
    send_msg("💻 RustDesk faqat Windowsda ishlaydi");
}

// ==================== CALLBACK HANDLERLARI ====================

fn handle_callback(cb_id: &str, data: &str) {
    // fd:N — fayl brauzerida papkaga kirish
    if data.starts_with("fd:") {
        answer_cb(cb_id, "📁 Ochilmoqda...");
        if let Ok(idx) = data[3..].parse::<usize>() {
            let path = STATE
                .lock()
                .ok()
                .and_then(|s| {
                    if idx < s.file_entries.len() && s.file_is_dir.get(idx).copied().unwrap_or(false)
                    {
                        let name = &s.file_entries[idx];
                        Some(
                            std::path::Path::new(&s.file_path)
                                .join(name)
                                .to_string_lossy()
                                .to_string(),
                        )
                    } else {
                        None
                    }
                });
            if let Some(p) = path {
                handle_files(&p);
            }
        }
        return;
    }

    match data {
        // ===== SCREENSHOT =====
        "ss" => {
            answer_cb(cb_id, "📸 Olinmoqda...");
            log_event("📸 Skrinshot so'raldi");
            if let Some(img) = screenshot() {
                send_photo_msg(&build_text("📸 Skrinshot"), img);
            } else {
                send_msg("❌ Skrinshot olib bo'lmadi");
            }
        }

        // ===== WEBCAM =====
        "wc" => {
            answer_cb(cb_id, "📹 Olinmoqda...");
            log_event("📹 Webcam so'raldi");
            if let Some(img) = webcam_capture() {
                send_photo_msg(&build_text("📹 Webcam"), img);
            } else {
                send_msg("❌ Webcam olib bo'lmadi\n(Kamera ulangan va ruxsat berilganligini tekshiring)");
            }
        }

        // ===== STATUS =====
        "st" => {
            answer_cb(cb_id, "⚙️ Yuklanmoqda...");
            log_event("⚙️ Status so'raldi");
            handle_status();
        }

        // ===== FAYLLAR =====
        "fl" => {
            answer_cb(cb_id, "📁 Fayllar");
            log_event("📁 Fayllar ochildi");
            handle_files("C:\\");
        }
        "fu" => {
            answer_cb(cb_id, "⬆️");
            let path = STATE
                .lock()
                .map(|s| s.file_path.clone())
                .unwrap_or_default();
            if let Some(parent) = std::path::Path::new(&path).parent() {
                handle_files(&parent.to_string_lossy());
            } else {
                handle_files("C:\\");
            }
        }
        "fm" => {
            answer_cb(cb_id, "");
            send_menu();
        }

        // ===== LOGLAR =====
        "lg" => {
            answer_cb(cb_id, "📄 Loglar");
            let text = LOGS
                .lock()
                .map(|v| {
                    if v.is_empty() {
                        "📄 Loglar bo'sh".into()
                    } else {
                        let lines: Vec<_> = v.iter().rev().take(20).cloned().collect();
                        format!("📄 <b>Loglar:</b>\n\n{}", lines.join("\n"))
                    }
                })
                .unwrap_or_else(|_| "❌ Xato".into());
            send_msg(&text);
        }

        // ===== TERMINAL =====
        "tm" => {
            answer_cb(cb_id, "💻 Buyruq yozing");
            send_msg(
                "💻 <b>Terminal rejimi</b>\n\n\
                 Buyruqni yozing, masalan:\n\
                 <code>ipconfig</code>\n\
                 <code>tasklist</code>\n\
                 <code>dir C:\\</code>\n\n\
                 /menu — menyuga qaytish",
            );
        }

        // ===== REMOTE DESKTOP (RUSTDESK) =====
        "rd" => {
            answer_cb(cb_id, "💻 RustDesk yuklanmoqda...");
            log_event("💻 RustDesk so'raldi");
            handle_rustdesk();
        }
        "rr" => {
            answer_cb(cb_id, "🔄 Yangilanmoqda...");
            handle_rustdesk();
        }

        // ===== QULFLASH =====
        "lk" => {
            answer_cb(cb_id, "🔒 Qulflanmoqda...");
            log_event("🔒 Qulflash");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("rundll32.exe")
                    .arg("user32.dll,LockWorkStation")
                    .status();
            }
            send_msg("🔒 Kompyuter qulflandi");
        }

        // ===== RESTART =====
        "rs" => {
            answer_cb(cb_id, "🔄 30s da restart...");
            log_event("🔄 Restart (30s)");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("shutdown")
                    .args(["/r", "/t", "30"])
                    .status();
            }
            send_msg(
                "🔄 30 soniyada qayta ishga tushadi\n✅ <b>Bekor qilish</b> — bekor qilish uchun",
            );
        }

        // ===== O'CHIRISH =====
        "sd" => {
            answer_cb(cb_id, "⏹ 30s da o'chadi...");
            log_event("⏹ O'chirish (30s)");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("shutdown")
                    .args(["/s", "/t", "30"])
                    .status();
            }
            send_msg("⏹ 30 soniyada o'chadi\n✅ <b>Bekor qilish</b> — bekor qilish uchun");
        }

        // ===== KILL =====
        "kl" => {
            answer_cb(cb_id, "🔴 O'chirilmoqda...");
            log_event("🔴 Kill");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("shutdown")
                    .args(["/s", "/t", "0", "/f"])
                    .status();
            }
        }

        // ===== BEKOR QILISH =====
        "ca" => {
            answer_cb(cb_id, "✅ Bekor qilindi");
            log_event("✅ Bekor qilish");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("shutdown").arg("/a").status();
            }
            send_msg("✅ Restart / O'chirish bekor qilindi");
        }

        // ===== QAYTA NOMLASH =====
        "rn" => {
            answer_cb(cb_id, "✏️ Yangi nom yozing");
            if let Ok(mut st) = STATE.lock() {
                st.waiting_rename = true;
            }
            send_msg("✏️ <b>Qayta nomlash</b>\n\nYangi nomni yozing:");
        }

        // ===== UNINSTALL =====
        "un" => {
            answer_cb(cb_id, "🗑 Tasdiqlaysizmi?");
            let kb = serde_json::json!({"inline_keyboard": [
                [{"text": "✅ Ha, o'chirish", "callback_data": "uy"},
                 {"text": "❌ Yo'q", "callback_data": "fm"}]
            ]});
            send_msg_with_kb("🗑 <b>Dasturni to'xtatmoqchimisiz?</b>\n\nDastur o'chib qoladi.", &kb);
        }
        "uy" => {
            answer_cb(cb_id, "👋 Xayr!");
            log_event("🗑 Uninstall — dastur to'xtatildi");
            send_msg("👋 Dastur to'xtatildi.\nQayta ishga tushirish uchun .exe ni oching.");
            thread::sleep(Duration::from_secs(1));
            std::process::exit(0);
        }

        // ===== ORQAGA =====
        "bk" => {
            answer_cb(cb_id, "");
            send_msg("👋 Menyu yopildi\n/menu — qayta ochish");
        }

        _ => {
            answer_cb(cb_id, "❓");
        }
    }
}

// ==================== BOT POLLING ====================

fn bot_loop() {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap();
    let mut offset: i64 = 0;

    loop {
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
                thread::sleep(Duration::from_secs(5));
                continue;
            }
        };

        if let Some(updates) = body["result"].as_array() {
            for upd in updates {
                offset = upd["update_id"].as_i64().unwrap_or(0) + 1;

                // Callback query (inline tugmalar)
                if let Some(cb) = upd.get("callback_query") {
                    let cb_id = cb["id"].as_str().unwrap_or("");
                    let data = cb["data"].as_str().unwrap_or("");
                    let chat_id = cb["message"]["chat"]["id"].to_string();
                    if chat_id == CHAT_ID {
                        handle_callback(cb_id, data);
                    }
                }

                // Matnli xabar
                if let Some(msg) = upd.get("message") {
                    let chat_id = msg["chat"]["id"].to_string();
                    if chat_id != CHAT_ID {
                        continue;
                    }
                    let text = msg["text"].as_str().unwrap_or("");

                    // Qayta nomlash rejimi
                    let is_rename = STATE
                        .lock()
                        .map(|s| s.waiting_rename)
                        .unwrap_or(false);

                    if is_rename && !text.is_empty() && !text.starts_with('/') {
                        if let Ok(mut st) = STATE.lock() {
                            st.display_name = text.to_string();
                            st.waiting_rename = false;
                        }
                        log_event(&format!("✏️ Nom o'zgardi: {}", text));
                        send_msg(&format!(
                            "✅ Nom o'zgardi: <b>{}</b>",
                            html_escape(text)
                        ));
                        continue;
                    }

                    if text == "/menu"
                        || text == "/start"
                        || text.starts_with("/menu@")
                        || text.starts_with("/start@")
                    {
                        // Rename rejimini bekor qilish
                        if let Ok(mut st) = STATE.lock() {
                            st.waiting_rename = false;
                        }
                        send_menu();
                    } else if !text.is_empty() && !text.starts_with('/') {
                        log_event(&format!("💻 {}", text));
                        handle_terminal(text);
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

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        if msg == WM_WTSSESSION_CHANGE && wp as u32 == WTS_SESSION_UNLOCK {
            super::send_notify_async("🔓 Kompyuter qulfdan ochildi");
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
            if hwnd == 0 {
                return;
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
    log_event("✅ Dastur ishga tushdi");

    #[cfg(windows)]
    {
        send_notify_async("✅ Kompyuter yoqildi (tizimga kirildi)");
        thread::spawn(|| bot_loop());
        win::run();
    }

    #[cfg(not(windows))]
    {
        send_notify("Test xabar");
        bot_loop();
    }
}
