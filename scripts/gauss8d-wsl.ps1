# Inicia o Gauss8D (invram-run) dentro do WSL2, com a mesma janela e penalidade
# configuradas no IAM. O invram-run e o modelo precisam estar instalados na distro
# (veja a seção "Gauss8D" do README).
#
# Uso (PowerShell):
#   powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1
#   powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -Engram full -MaxSeqLen 262144
#   powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -ModelDir 'H:\Gauss8D\zero-engram'
#   powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -ModelDir 'H:\Gauss8D\full-engram' -Engram full
param(
    [string]$Distro = "Ubuntu-24.04",
    [string]$InvramBin = "~/.venvs/invram/bin/invram-run",
    [string]$ModelDir = "~/qwen4-12gb-1m",
    [string]$ModelName = "invram-g8d-local",
    [ValidateSet("auto", "none", "full")][string]$Engram = "none",
    [int]$MaxSeqLen = 131072,
    [double]$PresencePenalty = 1.0,
    [int]$Port = 8088,
    [string]$HostAddr = "127.0.0.1",
    [int]$ParkIdleSeconds = 300,
    [switch]$NoPark,
    [switch]$NoThink
)
$ErrorActionPreference = "Stop"

if ($MaxSeqLen -lt 256 -or $MaxSeqLen -gt 1000000) {
    throw "MaxSeqLen deve estar entre 256 e 1000000 (1M)."
}
if ($PresencePenalty -lt -2 -or $PresencePenalty -gt 2) {
    throw "PresencePenalty deve estar entre -2 e 2."
}
if ($Port -lt 1 -or $Port -gt 65535) {
    throw "Porta inválida."
}
if ($ParkIdleSeconds -lt 0) {
    throw "ParkIdleSeconds não pode ser negativo."
}
# Caminho Windows (ex.: H:\Gauss8D\zero-engram) vira /mnt/h/Gauss8D/zero-engram no WSL.
if ($ModelDir -match '^([A-Za-z]):[\\/](.*)$') {
    $ModelDir = "/mnt/$($Matches[1].ToLowerInvariant())/$($Matches[2] -replace '\\','/')"
}
if (-not (Get-Command wsl.exe -ErrorAction SilentlyContinue)) {
    throw "WSL não encontrado. O invram-run é Linux-only: use WSL2 ou Docker (veja o README, seção Gauss8D)."
}

$check = & wsl.exe -d $Distro -- true 2>&1
if ($LASTEXITCODE -ne 0) {
    Write-Host "Não consegui iniciar a distro WSL '$Distro'." -ForegroundColor Red
    Write-Host ($check | Out-String)
    Write-Host "Se o disco da distro estiver ausente, reinstale-a ou use Docker Desktop (veja o README)." -ForegroundColor Yellow
    exit 1
}

$parts = @(
    "exec", $InvramBin, "serve",
    "--model", $ModelDir,
    "--model-name", $ModelName,
    "--host", $HostAddr,
    "--port", "$Port",
    "--max-seq-len", "$MaxSeqLen",
    "--presence-penalty", "$PresencePenalty",
    "--loop-escape", "rollback",
    "--ram-budget", "auto"
)
if ($Engram -ne "auto") { $parts += @("--engram", $Engram) }
if ($NoPark) { $parts += @("--park", "none") } else { $parts += @("--park", "ram", "--park-idle-seconds", "$ParkIdleSeconds") }
if ($NoThink) { $parts += "--no-think" }

Write-Host "Iniciando Gauss8D no WSL ($Distro) em http://127.0.0.1:$Port ..." -ForegroundColor Cyan
Write-Host "  modelo: $ModelDir | janela: $MaxSeqLen | presence_penalty: $PresencePenalty | engram: $Engram" -ForegroundColor DarkGray
& wsl.exe -d $Distro -- bash -lc ($parts -join " ")
