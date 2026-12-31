#requires -Version 5.1
<#
.SYNOPSIS
    Устанавливает локально собранную сборку Axiom Lightning поверх установленной,
    сохраняя профили и пользовательские плагины.

.DESCRIPTION
    Это инструмент разработчика: он не использует MSI, не проверяет подпись релиза
    и не публикует ничего в GitHub. Перед установкой закройте все окна и фоновые
    процессы Axiom Lightning. Скрипт копирует новый EXE, встроенные правила
    AdBlock, отдельные данные списков, SDK и документацию. Резервная копия заменённых файлов сохраняется
    в %LOCALAPPDATA%\AxiomLightning\LocalBackups.

    После установки в браузере остаются профили, история, настройки, вкладки и
    установленные пользователем плагины. Для обычных пользователей предназначен
    штатный MSI и подписанные обновления.

.EXAMPLE
    powershell -NoProfile -File .\install-local.ps1
    Установит содержимое .\target\release в стандартную папку установки.

.EXAMPLE
    powershell -NoProfile -File .\install-local.ps1 -InstallDir 'D:\Apps\Axiom Lightning' -DryRun
    Покажет, какие файлы будут заменены, ничего не записывая.
#>
[CmdletBinding()]
param(
    [string]$Source,
    [string]$InstallDir,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repo = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }
if (!$Source) { $Source = Join-Path $repo 'target\release' }
if (!$InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\Axiom Lightning' }
$sourceExe = Join-Path $Source 'axiom-lightning.exe'
if (!(Test-Path -LiteralPath $sourceExe -PathType Leaf)) {
    throw "Не найден локальный EXE: $sourceExe. Сначала соберите его: cargo build --release --locked --offline --features adblock"
}
if (!(Test-Path -LiteralPath $InstallDir -PathType Container)) {
    throw "Папка установки не найдена: $InstallDir. Укажите её через -InstallDir."
}
$InstallDir = (Resolve-Path -LiteralPath $InstallDir).Path
$targetExe = Join-Path $InstallDir 'axiom-lightning.exe'
if (!(Test-Path -LiteralPath $targetExe -PathType Leaf)) {
    throw "В папке установки нет axiom-lightning.exe: $InstallDir. Укажите установленную копию через -InstallDir."
}

$info = (Get-Item -LiteralPath $sourceExe).VersionInfo
if ($info.ProductName -ne 'Axiom Lightning') {
    throw "Неожиданный файл: $sourceExe не является Axiom Lightning."
}

# Процессы того же EXE держат файлы открытыми. Чужие профили и portable-копии
# в других папках не трогаем и не закрываем.
$running = @(Get-Process -Name 'axiom-lightning' -ErrorAction SilentlyContinue | Where-Object {
    try { $_.Path -and ([IO.Path]::GetFullPath($_.Path) -ieq [IO.Path]::GetFullPath($targetExe)) } catch { $false }
})
if ($running.Count -gt 0) {
    throw "Закройте Axiom Lightning (включая значки в трее и фоновые процессы) и повторите: PID $($running.Id -join ', ')."
}

# Полный набор файлов локальной сборки. Пользовательские плагины лежат в профиле
# и сюда не входят; в папке установки обновляется только встроенный AdBlock.
$companions = [Collections.Generic.List[string]]::new()
$rules = Join-Path $repo 'plugins\lightning-adblock.json'
if (Test-Path -LiteralPath $rules -PathType Leaf) { $companions.Add($rules) }
# The complete optional data engine needs separate hash-pinned list files.
# Do not let a standalone developer EXE silently replace the full package
# without its companions. A Core-only build has no such data marker.
$binaryText = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($sourceExe))
if ($binaryText.Contains('easylist-lightning.txt') -or
    ((Test-Path -LiteralPath (Join-Path $repo 'resources/adblock')) -and $binaryText.Contains('plugins/lightning-adblock.json'))) {
    . "$repo/installer/adblock-resources.ps1"
    $listResources = @(Get-LightningAdBlockResources $repo $binaryText)
    foreach ($resource in $listResources) { $companions.Add($resource.FullName) }
    . "$repo/installer/adblock-dnr-resources.ps1"
    if (Test-LightningDnrResourceRequirement $repo $binaryText) {
        $dnrResources = @(Get-LightningDnrResources $repo $binaryText)
        foreach ($resource in $dnrResources) { $companions.Add($resource.FullName) }
    }
}
foreach ($name in @('LICENSE', 'README.md', 'AGENT.md', 'ADBLOCK.md', 'UPDATES.md', 'TOOLS.md',
    'CONTRACT.md', 'SECURITY.md', 'THIRD_PARTY.md', 'DEPENDENCIES.md', 'QA.md', 'ROADMAP.md', 'BUGS.md')) {
    $file = Join-Path $repo $name
    if (Test-Path -LiteralPath $file -PathType Leaf) { $companions.Add($file) }
}
$sdkRoot = Join-Path $repo 'sdk'
if (Test-Path -LiteralPath $sdkRoot -PathType Container) {
    Get-ChildItem -LiteralPath $sdkRoot -Recurse -File | ForEach-Object { $companions.Add($_.FullName) }
}

$hash = {
    param([string]$Path)
    if (Test-Path -LiteralPath $Path -PathType Leaf) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() } else { $null }
}
function Get-RelativePath([string]$Base, [string]$Path) {
    $prefix = [IO.Path]::GetFullPath($Base).TrimEnd('\') + '\'
    $full = [IO.Path]::GetFullPath($Path)
    if (!$full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Файл вне каталога проекта: $Path"
    }
    $full.Substring($prefix.Length)
}
$sourceHash = & $hash $sourceExe
$plan = [Collections.Generic.List[object]]::new()
$plan.Add([pscustomobject]@{ Relative = 'axiom-lightning.exe'; Source = $sourceExe; Target = $targetExe; Hash = $sourceHash })
foreach ($file in $companions) {
    $relative = Get-RelativePath $repo $file
    $target = Join-Path $InstallDir $relative
    $plan.Add([pscustomobject]@{ Relative = $relative; Source = $file; Target = $target; Hash = (& $hash $file) })
}

Write-Host "Источник:  $repo"
Write-Host "Установка: $InstallDir"
Write-Host "Версия:    $($info.ProductVersion)"
if ($DryRun) {
    $plan | ForEach-Object {
        $state = if (Test-Path -LiteralPath $_.Target -PathType Leaf) {
            if ((& $hash $_.Target) -eq $_.Hash) { 'без изменений' } else { 'заменить' }
        } else { 'добавить' }
        '{0,-12} {1}' -f $state, $_.Relative
    }
    return
}

$backupRoot = Join-Path $env:LOCALAPPDATA ("AxiomLightning\LocalBackups\" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
$backup = [Collections.Generic.List[object]]::new()
$staged = [Collections.Generic.List[object]]::new()
$committed = [Collections.Generic.List[object]]::new()
try {
    New-Item -ItemType Directory -Force -Path $backupRoot | Out-Null
    foreach ($item in $plan) {
        $existed = Test-Path -LiteralPath $item.Target -PathType Leaf
        if ($existed) {
            $backupFile = Join-Path $backupRoot $item.Relative
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $backupFile) | Out-Null
            Copy-Item -LiteralPath $item.Target -Destination $backupFile -Force
            $backup.Add([pscustomobject]@{ Target = $item.Target; File = $backupFile })
        }
        if ((& $hash $item.Target) -eq $item.Hash) { continue }
        $folder = Split-Path -Parent $item.Target
        New-Item -ItemType Directory -Force -Path $folder | Out-Null
        $stagedFile = $item.Target + '.local-new'
        Copy-Item -LiteralPath $item.Source -Destination $stagedFile -Force
        if ((& $hash $stagedFile) -ne $item.Hash) { throw "Копия повреждена: $($item.Relative)" }
        $staged.Add([pscustomobject]@{ Target = $item.Target; Stage = $stagedFile; Existed = $existed; Hash = $item.Hash })
    }
    # Сначала коммитим EXE, затем спутники. При ошибке возвращаем все уже
    # заменённые файлы из резервной копии.
    foreach ($entry in ($staged | Sort-Object { $_.Target -notlike '*\axiom-lightning.exe' })) {
        Move-Item -LiteralPath $entry.Stage -Destination $entry.Target -Force
        $committed.Add($entry)
    }
    foreach ($entry in $committed) {
        if ((& $hash $entry.Target) -ne $entry.Hash) { throw "Проверка после записи не прошла: $($entry.Target)" }
    }
    $record = [ordered]@{
        installed_at = (Get-Date).ToString('o')
        source = $repo
        version = $info.ProductVersion
        backup = $backupRoot
        replaced = @($committed | ForEach-Object { Get-RelativePath $InstallDir $_.Target })
    }
    $json = $record | ConvertTo-Json -Depth 4
    [IO.File]::WriteAllText((Join-Path $backupRoot 'install.json'), $json, [Text.UTF8Encoding]::new($false))
} catch {
    $failure = $_
    foreach ($entry in $committed) {
        $old = $backup | Where-Object Target -CEQ $entry.Target | Select-Object -First 1
        try {
            if ($old) { Copy-Item -LiteralPath $old.File -Destination $entry.Target -Force }
            elseif (!$entry.Existed) { Remove-Item -LiteralPath $entry.Target -Force -ErrorAction SilentlyContinue }
        } catch { Write-Warning "Не удалось откатить $($entry.Target): $_" }
    }
    foreach ($entry in $staged) { Remove-Item -LiteralPath $entry.Stage -Force -ErrorAction SilentlyContinue }
    throw "Локальная установка не завершена, заменённые файлы восстановлены. $($failure.Exception.Message)"
}

$changed = @($committed).Count
Write-Host "Готово: обновлено файлов — $changed. Профили и пользовательские плагины не изменялись."
Write-Host "Резервная копия: $backupRoot"
if ($changed -eq 0) { Write-Host 'Установленная копия уже совпадает с локальной сборкой.' }
