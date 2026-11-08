# Compila MinimalEQHelper.exe con il compilatore C# incluso in Windows (.NET Framework 4)
$ErrorActionPreference = 'Stop'
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$bin = Join-Path $PSScriptRoot 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
# winexe: nessuna finestra di console, ma stdin/stdout funzionano lo stesso (sono pipe di MinimalEQ)
$out = if ($args.Count -gt 0) { $args[0] } else { "$bin\MinimalEQHelper.exe" }
& $csc /nologo /target:winexe /platform:x64 /optimize+ /win32icon:"$PSScriptRoot\helper.ico" /out:"$out" /r:System.Core.dll /r:System.Drawing.dll /r:System.Web.Extensions.dll /r:System.IO.Compression.dll /r:System.IO.Compression.FileSystem.dll "$PSScriptRoot\MinimalEQHelper.cs" "$PSScriptRoot\Engine.cs" "$PSScriptRoot\ExclEngine.cs" "$PSScriptRoot\Setup.cs" "$PSScriptRoot\Spectrum.cs" "$PSScriptRoot\Analysis.cs" "$PSScriptRoot\Catalog.cs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "OK -> $out"
