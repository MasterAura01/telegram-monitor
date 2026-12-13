# apply-patch.ps1
# Bu skript all-fixes.patch faylini Downloads papkasidan topib, loyihaga qo'llaydi.

$ErrorActionPreference = "Stop"

Write-Host "`n=== Unlock-Notify Patch Qo'llovchi ===" -ForegroundColor Cyan
Write-Host ""

# 1. Patchni Downloads papkasidan topish
$downloads = [System.IO.Path]::Combine($env:USERPROFILE, "Downloads")
$patchFile = Get-ChildItem -Path $downloads -Filter "all-fixes.patch" -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1

if (-not $patchFile) {
    Write-Host "XATO: 'all-fixes.patch' Downloads papkasida topilmadi!" -ForegroundColor Red
    Write-Host "Iltimos, all-fixes.patch faylini Downloads papkasiga ko'chiring." -ForegroundColor Yellow
    pause
    exit 1
}

Write-Host "[OK] Patch topildi: $($patchFile.FullName)" -ForegroundColor Green

# 2. Loyiha papkasini topish (Cargo.toml bor joy)
$projectDir = $null

# Avval joriy papkani tekshirish
if (Test-Path ".\Cargo.toml") {
    $projectDir = (Get-Location).Path
}

# Downloads yonidagi papkalarni tekshirish
if (-not $projectDir) {
    $searchPaths = @(
        "$env:USERPROFILE\Documents",
        "$env:USERPROFILE\Desktop",
        "$env:USERPROFILE\source\repos",
        "$env:USERPROFILE"
    )
    foreach ($searchPath in $searchPaths) {
        $found = Get-ChildItem -Path $searchPath -Filter "Cargo.toml" -Recurse -Depth 3 -ErrorAction SilentlyContinue |
            Where-Object {
                $content = Get-Content $_.FullName -Raw -ErrorAction SilentlyContinue
                $content -match 'name\s*=\s*"unlock-notify"'
            } | Select-Object -First 1
        if ($found) {
            $projectDir = $found.DirectoryName
            break
        }
    }
}

if (-not $projectDir) {
    Write-Host "XATO: 'unlock-notify' loyiha papkasi topilmadi!" -ForegroundColor Red
    Write-Host "Iltimos, skriptni loyiha papkasida ishga tushiring." -ForegroundColor Yellow
    pause
    exit 1
}

Write-Host "[OK] Loyiha topildi: $projectDir" -ForegroundColor Green
Set-Location $projectDir

# 3. Git apply bilan sinash
$gitApplied = $false
if (Get-Command git -ErrorAction SilentlyContinue) {
    Write-Host "`n[...] git apply bilan qo'llanmoqda..." -ForegroundColor Yellow
    try {
        git apply --check $patchFile.FullName 2>$null
        if ($LASTEXITCODE -eq 0) {
            git apply $patchFile.FullName
            if ($LASTEXITCODE -eq 0) {
                $gitApplied = $true
                Write-Host "[OK] git apply muvaffaqiyatli!" -ForegroundColor Green
            }
        }
    } catch {}
}

# 4. Agar git ishlamasa, qo'lda tuzatish
if (-not $gitApplied) {
    Write-Host "`n[...] Qo'lda tuzatilmoqda..." -ForegroundColor Yellow

    # --- Fix 1: Cargo.toml - json feature qo'shish ---
    $cargoPath = Join-Path $projectDir "Cargo.toml"
    if (Test-Path $cargoPath) {
        $cargo = Get-Content $cargoPath -Raw
        if ($cargo -notmatch '"json"') {
            $cargo = $cargo.Replace(
                'features = ["blocking", "form", "multipart", "rustls"]',
                'features = ["blocking", "form", "json", "multipart", "rustls"]'
            )
            Set-Content $cargoPath $cargo -NoNewline
            Write-Host "  [OK] Cargo.toml: json feature qo'shildi" -ForegroundColor Green
        } else {
            Write-Host "  [~] Cargo.toml: json allaqachon bor" -ForegroundColor DarkYellow
        }
    }

    # --- Fix 2-4: src/main.rs ---
    $mainPath = Join-Path $projectDir "src\main.rs"
    if (Test-Path $mainPath) {
        $main = Get-Content $mainPath -Raw

        # Fix 2: UTF-8 safe slicing
        if ($main -match 'name\.len\(\) > 18') {
            $main = $main.Replace(
                'let short = if name.len() > 18 {',
                'let short = if name.chars().count() > 18 {'
            )
            $main = $main.Replace(
                'format!("{}…", &name[..17])',
                'format!("{}…", name.chars().take(17).collect::<String>())'
            )
            Write-Host "  [OK] main.rs: UTF-8 slicing tuzatildi" -ForegroundColor Green
        } else {
            Write-Host "  [~] main.rs: UTF-8 allaqachon tuzatilgan" -ForegroundColor DarkYellow
        }

        # Fix 3: hwnd.is_null() -> hwnd == 0
        if ($main -match 'hwnd\.is_null\(\)') {
            $main = $main.Replace('if hwnd.is_null() {', 'if hwnd == 0 {')
            Write-Host "  [OK] main.rs: hwnd == 0 tuzatildi" -ForegroundColor Green
        } else {
            Write-Host "  [~] main.rs: hwnd allaqachon tuzatilgan" -ForegroundColor DarkYellow
        }

        # Fix 4: RustDesk integratsiyasi
        $oldRdBlock = @'
// ==================== REMOTE DESKTOP ====================

fn send_rdp_screenshot() {
    let kb = serde_json::json!({"inline_keyboard": [
        [{"text": "🔄 Yangilash", "callback_data": "rr"}],
        [{"text": "⬅️ Menyuga", "callback_data": "fm"}]
    ]});
    if let Some(img) = screenshot() {
        send_photo_with_kb("💻 Remote Desktop", img, &kb);
    } else {
        send_msg_with_kb("❌ Skrinshot olib bo'lmadi", &kb);
    }
}
'@

        $newRdBlock = @'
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
    let output = std::process::Command::new(exe_path)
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

    let _ = std::process::Command::new(&exe_path).spawn();
    thread::sleep(Duration::from_secs(4));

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
'@

        if ($main -match 'send_rdp_screenshot') {
            $main = $main.Replace($oldRdBlock, $newRdBlock)

            # Callback handlerlarni ham yangilash
            $main = $main.Replace(
                'answer_cb(cb_id, "💻 Remote Desktop");',
                'answer_cb(cb_id, "💻 RustDesk yuklanmoqda...");'
            )
            $main = $main.Replace(
                'log_event("💻 Remote Desktop ochildi");',
                'log_event("💻 RustDesk so''raldi");'
            )
            $main = $main.Replace('send_rdp_screenshot();', 'handle_rustdesk();')

            Write-Host "  [OK] main.rs: RustDesk integratsiyasi qo'shildi" -ForegroundColor Green
        } else {
            Write-Host "  [~] main.rs: RustDesk allaqachon qo'shilgan" -ForegroundColor DarkYellow
        }

        Set-Content $mainPath $main -NoNewline
    } else {
        Write-Host "  XATO: src\main.rs topilmadi!" -ForegroundColor Red
    }
}

Write-Host "`n=== Barcha tuzatishlar qo'llandi! ===" -ForegroundColor Green
Write-Host ""
Write-Host "Keyingi qadamlar:" -ForegroundColor Cyan
Write-Host "  1. BOT_TOKEN va CHAT_ID ni main.rs da to'ldiring"
Write-Host "  2. cargo build --release"
Write-Host "  3. target\release\unlock-notify.exe ni ishga tushiring"
Write-Host ""
pause
