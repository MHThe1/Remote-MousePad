# Regenerates the PNG app icons in ../public from app-icon.svg.
# Windows only: renders the SVG with headless Microsoft Edge, then scales it with System.Drawing.
#   powershell -ExecutionPolicy Bypass -File mobile/icons/generate-icons.ps1
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$svg = Join-Path $PSScriptRoot "app-icon.svg"
$public = (Resolve-Path (Join-Path $PSScriptRoot "..\public")).Path
$edge = @(
  "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
  "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $edge) { throw "Microsoft Edge not found" }

$icons = @(
  @{ Name = "apple-touch-icon.png"; Size = 180 }, # iPhone home screen
  @{ Name = "icon-192.png"; Size = 192 },         # Android / manifest
  @{ Name = "icon-512.png"; Size = 512 }          # Android splash / maskable
)

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("mouseremote-icons-" + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  # Render once at 1024px, then scale down for each size.
  $master = Join-Path $tmp "master.png"
  $uri = ([Uri](Resolve-Path $svg).Path).AbsoluteUri
  $edgeArgs = @(
    "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
    "--force-device-scale-factor=1", "--user-data-dir=$tmp\profile",
    "--window-size=1024,1024", "--screenshot=$master", $uri
  )
  Start-Process -FilePath $edge -ArgumentList $edgeArgs -Wait -WindowStyle Hidden
  if (-not (Test-Path $master)) { throw "Edge did not render $svg" }

  $src = [System.Drawing.Image]::FromFile($master)
  try {
    $wrap = New-Object System.Drawing.Imaging.ImageAttributes
    $wrap.SetWrapMode([System.Drawing.Drawing2D.WrapMode]::TileFlipXY) # no dark fringe at the edges
    foreach ($icon in $icons) {
      $size = $icon.Size
      # 24-bit RGB has no alpha channel: iOS paints transparent pixels black.
      $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
      $g = [System.Drawing.Graphics]::FromImage($bmp)
      $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
      $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
      $dest = New-Object System.Drawing.Rectangle 0, 0, $size, $size
      $g.DrawImage($src, $dest, 0, 0, $src.Width, $src.Height, [System.Drawing.GraphicsUnit]::Pixel, $wrap)
      $g.Dispose()
      $out = Join-Path $public $icon.Name
      $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
      $bmp.Dispose()
      "wrote $out ($size x $size)"
    }
  } finally {
    $src.Dispose()
  }
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
