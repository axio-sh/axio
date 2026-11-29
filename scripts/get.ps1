# Installs axio on Windows:
#   irm https://axio.sh/install.ps1 | iex
#
# It downloads the release binary and installs it only when its SHA-256 is
# the one in the release's SHA256SUMS.
#
# It runs as you, without elevation, writes only the install folder and
# leaves your PATH and profile alone. Read it before you run it.
#
# $env:AXIO_VERSION = 'X.Y.Z' picks a version (default: the latest release);
# $env:AXIO_INSTALL_DIR picks the folder (default: %LOCALAPPDATA%\Programs\axio).
# This file is umbra-me/axio's scripts/get.ps1; axio.sh serves a copy of it.

# A block of its own, so a failure ends the install and not the PowerShell
# window that `iex` runs it in.
& {
  $ErrorActionPreference = 'Stop'
  # Without this, Windows PowerShell 5.1 draws a progress bar per chunk and
  # the download takes many times longer.
  $ProgressPreference = 'SilentlyContinue'
  $repo = 'umbra-me/axio'
  $asset = 'axio-x86_64-pc-windows-msvc.exe'

  if ($PSVersionTable.PSVersion.Major -ge 6 -and -not $IsWindows) {
    throw 'axio: this installer is for Windows. Elsewhere: curl -fsSL https://axio.sh/install | sh'
  }
  # The one Windows binary is x86_64; Windows on Arm runs it too.
  $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
  if ($arch -ne 'AMD64' -and $arch -ne 'ARM64') {
    throw "axio: no release binary for Windows on $arch."
  }

  if ($env:AXIO_DOWNLOAD_URL) {
    $base = $env:AXIO_DOWNLOAD_URL # tests only
  } elseif ($env:AXIO_VERSION) {
    $base = "https://github.com/$repo/releases/download/v$($env:AXIO_VERSION.TrimStart('v'))"
  } else {
    $base = "https://github.com/$repo/releases/latest/download"
  }
  $dir = if ($env:AXIO_INSTALL_DIR) { $env:AXIO_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\axio' }

  # Windows PowerShell 5.1 does not offer TLS 1.2 unless asked.
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ("axio-" + [guid]::NewGuid())
  New-Item -ItemType Directory -Path $tmp | Out-Null
  try {
    $exe = Join-Path $tmp 'axio.exe'
    $sums = Join-Path $tmp 'SHA256SUMS'
    try { Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile $exe }
    catch { throw "axio: could not download $base/$asset ($($_.Exception.Message))" }
    try { Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sums }
    catch { throw "axio: could not download SHA256SUMS ($($_.Exception.Message))" }

    $want = $null
    foreach ($line in Get-Content $sums) {
      $hash, $name = $line -split '\s+', 2
      if ($name -and $name.TrimStart('*') -eq $asset) { $want = $hash }
    }
    $got = (Get-FileHash -Algorithm SHA256 $exe).Hash
    if (-not $want -or $want -ne $got) {
      throw "axio: $asset does not match SHA256SUMS; nothing was installed"
    }

    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $installed = Join-Path $dir 'axio.exe'
    try { Move-Item -Force $exe $installed }
    catch { throw "axio: could not write $installed; close any running axio and try again ($($_.Exception.Message))" }
  } finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  }

  # Reported by the copy just installed, not by whichever axio is on PATH.
  Write-Output "installed $(& $installed --version) in $dir"
  $first = Get-Command axio -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  $same = $first -and ((Resolve-Path $first.Source).Path -eq (Resolve-Path $installed).Path)
  if (-not $same) {
    if ($first) { Write-Output "the axio on your PATH is $($first.Source), not this copy" }
    Write-Output "put $dir first on your PATH, for example:"
    Write-Output "  [Environment]::SetEnvironmentVariable('Path', '$dir;' + [Environment]::GetEnvironmentVariable('Path', 'User'), 'User')"
    Write-Output 'then open a new terminal'
  }
  Write-Output 'next: axio starts a session and asks for a key the first time; axio --help lists the rest'
}
