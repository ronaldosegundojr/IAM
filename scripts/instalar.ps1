# Instalação do IAM no Windows (PowerShell). Uso: clique com o botão direito > Executar com PowerShell,
# ou no terminal:  powershell -ExecutionPolicy Bypass -File .\scripts\instalar.ps1
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$root = Split-Path -Parent $PSScriptRoot
$iamHome = Join-Path $env:USERPROFILE ".iam"
$bin = Join-Path $iamHome "bin"

Write-Host "== IAM: instalação ==" -ForegroundColor Cyan
function Update-SessionPath {
    $env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
    $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if ((Test-Path $cargoBin) -and ($env:Path -notlike "*$cargoBin*")) { $env:Path = "$cargoBin;$env:Path" }
}

function Test-MsvcLinker {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $false }
    $p = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return [bool]$p
}

Update-SessionPath
$needRust = -not (Get-Command cargo -ErrorAction SilentlyContinue)
$needMsvc = -not (Test-MsvcLinker)
if ($needRust -or $needMsvc) {
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        Write-Host "winget não encontrado. Instale manualmente:" -ForegroundColor Yellow
        Write-Host "  Rust: https://rustup.rs  |  Build Tools: https://visualstudio.microsoft.com/visual-cpp-build-tools/ (carga 'Desenvolvimento para desktop com C++')"
        exit 1
    }
    $faltando = @()
    if ($needMsvc) { $faltando += "Visual Studio Build Tools (compilador C++, ~2-6 GB)" }
    if ($needRust) { $faltando += "Rust (rustup)" }
    Write-Host "Falta instalar: $($faltando -join ' e ')" -ForegroundColor Yellow
    $resp = Read-Host "Instalar agora com o winget? [S/n]"
    if ($resp -eq "n") { exit 1 }
    if ($needMsvc) {
        Write-Host "Instalando Build Tools (pode demorar e pedir permissão de administrador)..."
        winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-package-agreements --accept-source-agreements `
            --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
    }
    if ($needRust) {
        Write-Host "Instalando Rust..."
        winget install --id Rustlang.Rustup -e --accept-package-agreements --accept-source-agreements
    }
    Update-SessionPath
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Host "Rust instalado, mas o terminal ainda não o enxerga. Feche e abra o PowerShell e rode o script de novo." -ForegroundColor Yellow
        exit 1
    }
    rustup default stable-x86_64-pc-windows-msvc | Out-Null
    if (-not (Test-MsvcLinker)) {
        Write-Host "As Build Tools não terminaram de instalar. Conclua a instalação (ou reinicie o PC) e rode o script de novo." -ForegroundColor Yellow
        exit 1
    }
}

Write-Host "Compilando (a primeira vez leva alguns minutos)..."
Push-Location $root
cargo build --release
if ($LASTEXITCODE -ne 0) { Pop-Location; Write-Host "A compilação falhou. Copie as últimas linhas do erro ao abrir uma issue no repositório." -ForegroundColor Red; exit 1 }
Pop-Location

New-Item -ItemType Directory -Force -Path $bin | Out-Null
Copy-Item (Join-Path $root "target\release\iam.exe") (Join-Path $bin "iam.exe") -Force

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$bin*") {
    [Environment]::SetEnvironmentVariable("Path", "$userPath;$bin", "User")
    $env:Path = "$env:Path;$bin"
    Write-Host "Adicionado ao PATH: $bin"
}

$iam = Join-Path $bin "iam.exe"
& $iam init

# Pastas de modelos padrão (LM Studio e Ollama), se existirem
$lmDir = Join-Path $env:USERPROFILE ".lmstudio\models"
$olDir = Join-Path $env:USERPROFILE ".ollama\models"
if (Test-Path $lmDir) { & $iam gguf add-dir $lmDir }
if (Test-Path $olDir) { & $iam gguf add-dir --ollama $olDir }

# llama.cpp (llama-server) para rodar GGUF direto, sem LM Studio aberto
if (-not (Test-Path (Join-Path $bin "llama-server.exe")) -and -not (Get-Command llama-server -ErrorAction SilentlyContinue)) {
    $resp = Read-Host "Baixar o llama.cpp (llama-server) agora? [S/n]"
    if ($resp -ne "n") {
        try {
            & (Join-Path $PSScriptRoot "baixar-llama.ps1")
        } catch {
            Write-Host "Não consegui baixar automaticamente: $_" -ForegroundColor Yellow
            Write-Host "Rode depois: powershell -ExecutionPolicy Bypass -File .\scripts\baixar-llama.ps1"
        }
    }
}

# OCR de PDFs escaneados: PDFium (renderiza qualquer PDF) e Tesseract (lê o texto das páginas)
if (-not (Test-Path (Join-Path $bin "pdfium.dll"))) {
    try { & $iam ocr install } catch { Write-Host "PDFium não baixado: $_ (rode depois: iam ocr install)" -ForegroundColor Yellow }
}
$tess = (Get-Command tesseract -ErrorAction SilentlyContinue) -or (Test-Path "$env:ProgramFiles\Tesseract-OCR\tesseract.exe")
if (-not $tess -and (Get-Command winget -ErrorAction SilentlyContinue)) {
    $resp = Read-Host "Instalar o Tesseract (OCR rápido de PDFs escaneados) com o winget? Marque 'Portuguese' em Additional language data. [S/n]"
    if ($resp -ne "n") { winget install -e --id UB-Mannheim.TesseractOCR }
}
& $iam ocr

& $iam doctor
Write-Host ""
Write-Host "Pronto! Abra um NOVO terminal (ou rode: `$env:Path += `";$bin`") e use:" -ForegroundColor Green
Write-Host "  iam            (chat no terminal)"
Write-Host "  iam serve --open   (interface web)"
