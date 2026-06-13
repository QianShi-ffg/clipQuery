param(
  [string]$Source = "",
  [string]$OutDir = "src-tauri/icons"
)

Add-Type -AssemblyName System.Drawing

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$target = Join-Path $root $OutDir
New-Item -ItemType Directory -Force -Path $target | Out-Null
if ([string]::IsNullOrWhiteSpace($Source)) {
  $Source = Join-Path $target "clipquery-reference.png"
}

function New-Canvas([int]$size) {
  $bitmap = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $graphics.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
  $graphics.Clear([System.Drawing.Color]::Transparent)
  return @{ Bitmap = $bitmap; Graphics = $graphics }
}

function Apply-RoundedAlphaMask([System.Drawing.Bitmap]$bitmap, [float]$radiusRatio, [float]$featherRatio) {
  $size = $bitmap.Width
  $radius = $size * $radiusRatio
  $feather = [Math]::Max(1.0, $size * $featherRatio)
  $inner = $radius - $feather

  for ($y = 0; $y -lt $size; $y++) {
    for ($x = 0; $x -lt $size; $x++) {
      $dx = [Math]::Max([Math]::Max($radius - $x - 0.5, $x + 0.5 - ($size - $radius)), 0)
      $dy = [Math]::Max([Math]::Max($radius - $y - 0.5, $y + 0.5 - ($size - $radius)), 0)
      if ($dx -le 0 -and $dy -le 0) {
        continue
      }

      $dist = [Math]::Sqrt(($dx * $dx) + ($dy * $dy))
      if ($dist -ge $radius) {
        $color = $bitmap.GetPixel($x, $y)
        $bitmap.SetPixel($x, $y, [System.Drawing.Color]::FromArgb(0, $color.R, $color.G, $color.B))
      }
      elseif ($dist -gt $inner) {
        $color = $bitmap.GetPixel($x, $y)
        $alphaScale = ($radius - $dist) / $feather
        $alpha = [Math]::Min(255, [Math]::Max(0, [int]($color.A * $alphaScale)))
        $bitmap.SetPixel($x, $y, [System.Drawing.Color]::FromArgb($alpha, $color.R, $color.G, $color.B))
      }
    }
  }
}

function Copy-CropToIcon([System.Drawing.Image]$sourceImage, [System.Drawing.Rectangle]$crop, [int]$size, [string]$outPath, [float]$radiusRatio = 0.225) {
  $canvas = New-Canvas $size
  $dest = [System.Drawing.Rectangle]::new(0, 0, $size, $size)
  $canvas.Graphics.DrawImage($sourceImage, $dest, $crop, [System.Drawing.GraphicsUnit]::Pixel)
  Apply-RoundedAlphaMask $canvas.Bitmap $radiusRatio 0.012
  $canvas.Bitmap.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
  $canvas.Graphics.Dispose()
  $canvas.Bitmap.Dispose()
}

function Write-Ico([array]$pngFiles, [string]$icoPath) {
  $stream = New-Object System.IO.FileStream($icoPath, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
  $writer = New-Object System.IO.BinaryWriter($stream)
  try {
    $writer.Write([UInt16]0)
    $writer.Write([UInt16]1)
    $writer.Write([UInt16]$pngFiles.Count)

    $payloads = @()
    foreach ($item in $pngFiles) {
      $bytes = [System.IO.File]::ReadAllBytes($item.Path)
      $payloads += ,@{ Size = $item.Size; Bytes = $bytes }
    }

    $offset = 6 + (16 * $payloads.Count)
    foreach ($item in $payloads) {
      $dim = if ($item.Size -eq 256) { 0 } else { [byte]$item.Size }
      $writer.Write([byte]$dim)
      $writer.Write([byte]$dim)
      $writer.Write([byte]0)
      $writer.Write([byte]0)
      $writer.Write([UInt16]1)
      $writer.Write([UInt16]32)
      $writer.Write([UInt32]$item.Bytes.Length)
      $writer.Write([UInt32]$offset)
      $offset += $item.Bytes.Length
    }

    foreach ($item in $payloads) {
      $writer.Write($item.Bytes)
    }
  }
  finally {
    $writer.Dispose()
    $stream.Dispose()
  }
}

if (!(Test-Path -LiteralPath $Source)) {
  throw "Source icon reference image not found: $Source"
}

$sourceImage = [System.Drawing.Image]::FromFile($Source)
try {
  # The user-provided reference image contains two finalized icons:
  # a desktop icon near the top and a tray icon near the bottom.
  $desktopCrop = [System.Drawing.Rectangle]::new(28, 124, 414, 414)
  $trayCrop = [System.Drawing.Rectangle]::new(175, 844, 150, 150)

  $sizes = @(16, 24, 32, 48, 64, 128, 256)
  $appPngFiles = @()
  $trayPngFiles = @()
  foreach ($size in $sizes) {
    $file = Join-Path $target "icon-$size.png"
    Copy-CropToIcon $sourceImage $desktopCrop $size $file
    $appPngFiles += @{ Size = $size; Path = $file }

    $trayFile = Join-Path $target "tray-$size.png"
    Copy-CropToIcon $sourceImage $trayCrop $size $trayFile
    $trayPngFiles += @{ Size = $size; Path = $trayFile }
  }

  Copy-CropToIcon $sourceImage $desktopCrop 512 (Join-Path $target "clipquery-icon-source.png")
  Copy-CropToIcon $sourceImage $trayCrop 256 (Join-Path $target "clipquery-tray-source.png")
  Write-Ico $appPngFiles (Join-Path $target "icon.ico")
  Write-Ico $trayPngFiles (Join-Path $target "tray.ico")
}
finally {
  $sourceImage.Dispose()
}

Write-Host "Generated ClipQuery icons from reference image in $target"
