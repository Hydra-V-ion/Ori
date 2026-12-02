# Installation d'Ori sous Windows 11.
# Usage : powershell -ExecutionPolicy Bypass -File scripts\install.ps1
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

function Log($msg) { Write-Host "`n==> $msg" -ForegroundColor Green }
function Has($cmd) { [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }
function Refresh-Path {
  $env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" +
              [Environment]::GetEnvironmentVariable("Path", "User") + ";$env:USERPROFILE\.cargo\bin"
}
function Winget-Install($id, $extra = @()) {
  winget install -e --id $id --accept-package-agreements --accept-source-agreements @extra
}
# Les commandes natives ne lèvent pas d'erreur seules : on contrôle le code de sortie.
function Check($what) {
  if ($LASTEXITCODE -ne 0) { throw "Échec : $what (code $LASTEXITCODE)." }
}

if (-not (Has winget)) {
  throw "winget est introuvable. Installe « Programme d'installation de l'application » depuis le Microsoft Store."
}

Write-Host "Espace requis : environ 30 Go (modèles Ollama, compilation Rust)." -ForegroundColor Yellow

Log "WebView2"
$wv = Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue
if (-not $wv) { Winget-Install "Microsoft.EdgeWebView2Runtime"; Check "WebView2" }

Log "Node.js (>= 22.18 requis par open-bot-avatar)"
$nodeOk = $false
if (Has node) {
  $v = (node -p "process.versions.node") -split '\.'
  $nodeOk = ([int]$v[0] -gt 22) -or ([int]$v[0] -eq 22 -and [int]$v[1] -ge 18)
}
if (-not $nodeOk) { Winget-Install "OpenJS.NodeJS.LTS"; Check "Node.js"; Refresh-Path }

Log "Visual Studio Build Tools (C++)"
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasVC = $false
if (Test-Path $vswhere) {
  $hasVC = [bool](& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
}
if (-not $hasVC) {
  Winget-Install "Microsoft.VisualStudio.2022.BuildTools" @(
    "--override", "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
  )
  Check "Build Tools C++"
}

Log "Rust (rustup, toolchain MSVC)"
Refresh-Path
if (-not (Has cargo)) {
  $init = Join-Path $env:TEMP "rustup-init.exe"
  Invoke-WebRequest "https://win.rustup.rs/x86_64" -OutFile $init
  & $init -y --default-toolchain stable-msvc
  Check "rustup"
  Refresh-Path
}

Log "Ollama"
if (-not (Has ollama)) { Winget-Install "Ollama.Ollama"; Check "Ollama"; Refresh-Path }
$ollamaUp = $true
try { Invoke-WebRequest "http://localhost:11434/api/tags" -UseBasicParsing -TimeoutSec 3 | Out-Null }
catch { $ollamaUp = $false }
if (-not $ollamaUp) {
  Start-Process ollama -ArgumentList "serve" -WindowStyle Hidden -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 3
}

Log "Modèles Ollama (config\models.json : texte par niveau + vision)"
$models = (Get-Content "config\models.json" -Raw | ConvertFrom-Json).PSObject.Properties.Value
$installed = (ollama list) | Select-Object -Skip 1 | ForEach-Object { ($_ -split '\s+')[0] }
foreach ($m in $models) {
  if ($installed -contains $m) {
    Write-Host "✓ $m déjà présent"
  } else {
    ollama pull $m
    Check "ollama pull $m"
  }
}

Log "npm install"
npm.cmd install
Check "npm install"

Log "Vérification TypeScript (npm run build)"
npm.cmd run build
Check "vérification TypeScript"

Log "Génération des icônes"
npm.cmd run icon
Check "génération des icônes"

Log "Compilation release (binaire seul)"
npm.cmd run tauri build -- --no-bundle
Check "compilation"

$exe = (Resolve-Path "src-tauri\target\release\ori.exe").Path

$ans = Read-Host "Lancer Ori au démarrage de Windows ? [o/N]"
if ($ans -match '^[oOyY]$') {
  $shell = New-Object -ComObject WScript.Shell
  $startup = [Environment]::GetFolderPath("Startup")
  $lnk = $shell.CreateShortcut((Join-Path $startup "Ori.lnk"))
  $lnk.TargetPath = $exe
  $lnk.WorkingDirectory = Split-Path $exe
  $lnk.Save()
  Write-Host "Raccourci créé dans le dossier Démarrage."
}

Log "Ori est prêt"
Write-Host "Lancer : $exe"
