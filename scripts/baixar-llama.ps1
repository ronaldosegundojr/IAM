# Baixa o llama.cpp (llama-server) mais recente para ~/.iam/bin sem usar a API do GitHub (evita limite de requisições).
# Uso: powershell -ExecutionPolicy Bypass -File .\scripts\baixar-llama.ps1 [-Tipo cuda|vulkan|cpu] [-Tag b12939]
param([string]$Tipo = "", [string]$Tag = "")
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ProgressPreference = "SilentlyContinue"   # deixa o Invoke-WebRequest muito mais rápido no PowerShell 5.1
$bin = Join-Path $env:USERPROFILE ".iam\bin"
New-Item -ItemType Directory -Force -Path $bin | Out-Null

if (-not $Tipo) { $Tipo = if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) { "cuda" } else { "vulkan" } }
Write-Host "Procurando a versão mais recente do llama.cpp ($Tipo)..."

# As versões com binários usam tags "bNNNN". A "latest" do GitHub pode apontar para outra coisa,
# então lemos a página de releases e pegamos a maior tag bNNNN.
$pattern = switch ($Tipo) {
    "cuda"   { '^llama-.*-bin-win-cuda-12\.[0-9.]+-x64\.zip$' }
    "vulkan" { '^llama-.*-bin-win-vulkan-x64\.zip$' }
    default  { '^llama-.*-bin-win-cpu-x64\.zip$' }
}
if ($Tag) {
    $candidatas = @($Tag)
} else {
    $page = (Invoke-WebRequest "https://github.com/ggml-org/llama.cpp/releases" -UseBasicParsing).Content
    $candidatas = [regex]::Matches($page, 'releases/tag/(b\d+)') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique |
        Sort-Object { [int]($_.Substring(1)) } -Descending | Select-Object -First 8
}
if (-not $candidatas) { throw "não encontrei nenhuma versão bNNNN. Rode de novo com -Tag (ex.: -Tag b12939), vendo a versão em https://github.com/ggml-org/llama.cpp/releases" }

# a release mais nova pode ainda estar sem os binários (o build do GitHub termina depois): tenta as anteriores
$tag = $null; $main = $null; $names = @()
foreach ($c in $candidatas) {
    $html = (Invoke-WebRequest "https://github.com/ggml-org/llama.cpp/releases/expanded_assets/$c" -UseBasicParsing).Content
    $names = [regex]::Matches($html, 'releases/download/[^"/]+/([^"]+\.zip)') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique
    $main = $names | Where-Object { $_ -match $pattern } | Select-Object -First 1
    if ($main) { $tag = $c; break }
    Write-Host "  $c ainda sem o arquivo $Tipo para Windows, tentando a anterior..."
}
if (-not $main) { throw "nenhuma das versões recentes tem o arquivo para '$Tipo'. Tente -Tipo vulkan ou -Tag bNNNN." }
Write-Host "Versão: $tag"
$todos = @($main)
if ($Tipo -eq "cuda") {
    $cudart = $names | Where-Object { $_ -match '^cudart-llama-bin-win-cuda-12\.[0-9.]+-x64\.zip$' } | Select-Object -First 1
    if ($cudart) { $todos += $cudart }
}
foreach ($n in $todos) {
    $url = "https://github.com/ggml-org/llama.cpp/releases/download/$tag/$n"
    $zip = Join-Path $env:TEMP $n
    Write-Host "Baixando $n ..."
    Invoke-WebRequest $url -OutFile $zip -UseBasicParsing
    Expand-Archive $zip -DestinationPath $bin -Force
    Remove-Item $zip -Force
}
$exe = Get-ChildItem $bin -Recurse -Filter "llama-server.exe" | Select-Object -First 1
if (-not $exe) { throw "llama-server.exe não apareceu após extrair" }
if ($exe.DirectoryName -ne $bin) {
    # algumas versões extraem numa subpasta: move tudo para ~/.iam/bin
    Get-ChildItem $exe.DirectoryName | Move-Item -Destination $bin -Force
}
Write-Host "llama-server instalado em $bin ($tag, $Tipo)" -ForegroundColor Green
# --version escreve no stderr; cmd /c evita o falso "NativeCommandError" do PowerShell 5.1
cmd /c "`"$(Join-Path $bin 'llama-server.exe')`" --version 2>&1" | Select-Object -First 3
