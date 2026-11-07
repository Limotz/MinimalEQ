# Genera le icone di MinimalEQ (stesso disegno della versione 1.x): una per colore delle onde.
#   resources/icons/tray-<colore>.png (16 px), tray-<colore>@2x.png (32 px), window-<colore>.png (256 px)
#   resources/icon.png (512 px, arancione) per Linux/macOS; resources/icon.ico viene da MinimalEQ.ico
Add-Type -AssemblyName System.Drawing
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'resources\icons'
New-Item -ItemType Directory -Force $out | Out-Null

$waves = [ordered]@{
  arancione = @(255,106,61); rosso = @(235,64,80); rosa = @(236,72,153); viola = @(139,92,246)
  blu = @(59,130,246); ciano = @(20,184,206); verde = @(34,197,94); giallo = @(234,179,8)
}

function Draw-Logo([int]$s, [int[]]$rgb, [string]$file) {
  $bmp = New-Object System.Drawing.Bitmap $s, $s
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
  $k = $s / 32.0
  $r = 8 * $k; $d = $r * 2; $x = $k; $y = $k; $w = 30 * $k
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddArc($x, $y, $d, $d, 180, 90); $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
  $path.AddArc($x + $w - $d, $y + $w - $d, $d, $d, 0, 90); $path.AddArc($x, $y + $w - $d, $d, $d, 90, 90)
  $path.CloseFigure()
  $bg = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(32,32,37))
  $g.FillPath($bg, $path)
  $pts = [System.Drawing.PointF[]]@(
    (New-Object System.Drawing.PointF (5*$k), (19*$k)), (New-Object System.Drawing.PointF (10*$k), (12*$k)),
    (New-Object System.Drawing.PointF (15*$k), (21*$k)), (New-Object System.Drawing.PointF (21*$k), (9*$k)),
    (New-Object System.Drawing.PointF (27*$k), (16*$k)))
  $pen = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb($rgb[0],$rgb[1],$rgb[2])), (3*$k)
  $pen.LineJoin = 'Round'; $pen.StartCap = 'Round'; $pen.EndCap = 'Round'
  $g.DrawCurve($pen, $pts, 0.5)
  $g.Dispose(); $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

foreach ($name in $waves.Keys) {
  Draw-Logo 16 $waves[$name] (Join-Path $out "tray-$name.png")
  Draw-Logo 32 $waves[$name] (Join-Path $out "tray-$name@2x.png")
  Draw-Logo 256 $waves[$name] (Join-Path $out "window-$name.png")
}
Draw-Logo 512 $waves['arancione'] (Join-Path $root 'resources\icon.png')
$ico = Join-Path (Split-Path $root -Parent) 'MinimalEQ.ico'
if (Test-Path $ico) { Copy-Item $ico (Join-Path $root 'resources\icon.ico') -Force }
Write-Host "Icone create in $out"
