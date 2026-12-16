<#
  Generates packaging/windows/deezrust.ico (placeholder app icon: purple rounded square with
  four equaliser bars). Needs Windows PowerShell / pwsh on Windows (System.Drawing).

    pwsh packaging/windows/make-icon.ps1

  Replace the generated .ico with the real artwork whenever it exists; nothing else depends on how
  the file was made. Sizes 16, 24, 32, 48, 64, 128 and 256 px are stored as PNG frames.
#>
param([string]$Out = (Join-Path $PSScriptRoot 'deezrust.ico'))

Add-Type -AssemblyName System.Drawing

function New-Frame([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)

    $radius = $size * 0.22
    $d = $radius * 2
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc(0, 0, $d, $d, 180, 90)
    $path.AddArc($size - $d - 1, 0, $d, $d, 270, 90)
    $path.AddArc($size - $d - 1, $size - $d - 1, $d, $d, 0, 90)
    $path.AddArc(0, $size - $d - 1, $d, $d, 90, 90)
    $path.CloseFigure()
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush `
        (New-Object System.Drawing.PointF 0, 0), (New-Object System.Drawing.PointF $size, $size), `
        ([System.Drawing.Color]::FromArgb(255, 0xA2, 0x38, 0xFF)), ([System.Drawing.Color]::FromArgb(255, 0x4B, 0x1D, 0xA8))
    $g.FillPath($brush, $path)

    $white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
    $heights = 0.34, 0.60, 0.46, 0.72
    $barW = $size * 0.12
    $gap = $size * 0.06
    $x = ($size - (4 * $barW + 3 * $gap)) / 2
    foreach ($h in $heights) {
        $bh = $size * $h
        $g.FillRectangle($white, [single]$x, [single](($size - $bh) / 2), [single]$barW, [single]$bh)
        $x += $barW + $gap
    }
    $g.Dispose()

    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    return , $ms.ToArray()
}

$sizes = 16, 24, 32, 48, 64, 128, 256
$frames = foreach ($s in $sizes) { , (New-Frame $s) }

$fs = [System.IO.File]::Create($Out)
$w = New-Object System.IO.BinaryWriter $fs
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)   # ICONDIR
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]
    $w.Write([byte]($s % 256)); $w.Write([byte]($s % 256))                   # 256 is stored as 0
    $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$frames[$i].Length); $w.Write([uint32]$offset)
    $offset += $frames[$i].Length
}
foreach ($f in $frames) { $w.Write($f) }
$w.Dispose(); $fs.Dispose()
Write-Host "Wrote $Out"
