# Round-2 inputs that need an encoder: JPEG (small), large JPEG photo-like noise, EMF.
# Usage: pwsh -NoProfile -File make_inputs2.ps1 <outdir>
param([string]$OutDir)
Add-Type -AssemblyName System.Drawing
$jpgCodec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
function Save-Jpeg($bmp, $path, $q) {
  $ep = New-Object System.Drawing.Imaging.EncoderParameters 1
  $ep.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), ([long]$q)
  $bmp.Save($path, $jpgCodec, $ep)
}
# small JPEG 40x20 gradient
$b = New-Object System.Drawing.Bitmap 40, 20
for ($x = 0; $x -lt 40; $x++) { for ($y = 0; $y -lt 20; $y++) { $b.SetPixel($x, $y, [System.Drawing.Color]::FromArgb(255, $x * 6, $y * 12, 100)) } }
Save-Jpeg $b (Join-Path $OutDir 'r2_jpg.jpg') 90
$b.Dispose()
# large JPEG: 3000x2000 deterministic noise via LockBits
$w = 3000; $h = 2000
$b = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
$rect = New-Object System.Drawing.Rectangle 0, 0, $w, $h
$data = $b.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::WriteOnly, $b.PixelFormat)
$bytes = New-Object byte[] ($data.Stride * $h)
$rng = New-Object System.Random 12345
$rng.NextBytes($bytes)
[System.Runtime.InteropServices.Marshal]::Copy($bytes, 0, $data.Scan0, $bytes.Length)
$b.UnlockBits($data)
Save-Jpeg $b (Join-Path $OutDir 'r2_large.jpg') 92
$b.Dispose()
# EMF with an ellipse and a rectangle
$ref = New-Object System.Drawing.Bitmap 10, 10
$g0 = [System.Drawing.Graphics]::FromImage($ref)
$hdc = $g0.GetHdc()
$mf = New-Object System.Drawing.Imaging.Metafile (Join-Path $OutDir 'r2_emf.emf'), $hdc, ([System.Drawing.Imaging.EmfType]::EmfOnly)
$g0.ReleaseHdc($hdc); $g0.Dispose()
$g = [System.Drawing.Graphics]::FromImage($mf)
$g.FillEllipse([System.Drawing.Brushes]::Blue, 10, 10, 200, 100)
$g.DrawRectangle([System.Drawing.Pens]::Black, 5, 5, 210, 110)
$g.Dispose(); $mf.Dispose(); $ref.Dispose()
Get-ChildItem $OutDir -Filter 'r2_*' | Select-Object Name, Length
