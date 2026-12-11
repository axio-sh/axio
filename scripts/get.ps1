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
#
# To take axio out again, from the same folder:
#   $env:AXIO_UNINSTALL = '1'; irm https://axio.sh/install.ps1 | iex; $env:AXIO_UNINSTALL = $null
# To install ax-dev beside the release, without replacing axio:
#   powershell -File scripts/get.ps1 -Dev
#   $env:AXIO_DEV = '1'; irm https://axio.sh/install.ps1 | iex; $env:AXIO_DEV = $null
# This file is axio-sh/axio's scripts/get.ps1; axio.sh serves a copy of it.

# -File get.ps1 -Dev sets $args. iex does not, so AXIO_DEV=1 is the same switch.
$axDev = $false
foreach ($a in $args) {
  if ([string]$a -eq '-Dev' -or [string]$a -eq '-dev') { $axDev = $true }
}
if ($env:AXIO_DEV -eq '1') { $axDev = $true }

# A block of its own, so a failure ends the install and not the PowerShell
# window that `iex` runs it in.
& {
  $ErrorActionPreference = 'Stop'
  # Without this, Windows PowerShell 5.1 draws a progress bar per chunk and
  # the download takes many times longer.
  $ProgressPreference = 'SilentlyContinue'
  $repo = 'axio-sh/axio'
  $asset = 'axio-x86_64-pc-windows-msvc.exe'

  if ($PSVersionTable.PSVersion.Major -ge 6 -and -not $IsWindows) {
    throw 'axio: this installer is for Windows. Elsewhere: curl -fsSL https://axio.sh/install | sh'
  }
  # The folder is settled before anything is written or removed.
  $dir = if ($env:AXIO_INSTALL_DIR) { $env:AXIO_INSTALL_DIR }
    elseif ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'Programs\axio' }
    else { throw 'axio: LOCALAPPDATA is not set, so there is no default folder; set $env:AXIO_INSTALL_DIR to the one to use' }

  # Removes ax-dev only. The release axio.exe stays.
  if ($env:AXIO_UNINSTALL -and $axDev) {
    $dev = Join-Path $dir 'ax-dev.exe'
    if (Test-Path -LiteralPath $dev -PathType Leaf) {
      try { Remove-Item -LiteralPath $dev -Force }
      catch { throw "axio: could not remove $dev; close any running ax-dev and try again ($($_.Exception.Message))" }
      Write-Output "removed ax-dev from $dir"
    } else {
      Write-Output "no ax-dev in $dir; nothing was removed"
    }
    if ($env:LOCALAPPDATA) {
      $cache = Join-Path $env:LOCALAPPDATA 'axio-dev'
      if (Test-Path -LiteralPath $cache -PathType Container) {
        Write-Output "dev builds and their settings are still in $cache; remove that folder to erase them"
      }
    }
    Write-Output 'the release axio was left as it is'
    return
  }
  # Removes what this script puts in the install folder and nothing else:
  # axio, and the copy an update leaves beside it. Keys, settings and
  # sessions are the person's; it says where they are.
  if ($env:AXIO_UNINSTALL) {
    # Worked out first, so nothing can fail after a file is gone.
    $user = if ($env:HOME) { $env:HOME } else { $env:USERPROFILE }
    $kept = if ($env:AXIO_HOME) { $env:AXIO_HOME } elseif ($user) { Join-Path $user '.axio\agent' } else { $null }
    $found = $false
    foreach ($name in 'axio.exe', 'axio.old') {
      $file = Join-Path $dir $name
      if (Test-Path -LiteralPath $file -PathType Leaf) {
        try { Remove-Item -LiteralPath $file -Force }
        catch { throw "axio: could not remove $file; close any running axio and try again ($($_.Exception.Message))" }
        $found = $true
      }
    }
    if ($found) { Write-Output "removed axio from $dir" } else { Write-Output "no axio in $dir; nothing was removed" }
    $left = Get-Command axio -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($left) { Write-Output "another axio is still on your PATH: $($left.Source)" }
    if ($kept -and (Test-Path -LiteralPath $kept -PathType Container)) {
      Write-Output "your keys, settings and sessions are still in $kept; remove that folder to erase them"
    }
    return
  }
  # The one Windows binary is x86_64; Windows on Arm runs it too.
  $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
  if ($axDev) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
      throw 'axio: no cargo to build ax-dev with. Install Rust from https://rustup.rs, then run this again.'
    }
    Write-Output 'axio: building ax-dev from main, which takes a few minutes'
    $devTmp = Join-Path ([IO.Path]::GetTempPath()) ("axio-dev-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $devTmp | Out-Null
    try {
      $root = Join-Path $devTmp 'build'
      & cargo install --git "https://github.com/$repo" --locked --root $root axio-dev
      if ($LASTEXITCODE -ne 0) { throw 'axio: could not build ax-dev' }
      $built = Join-Path $root 'bin\ax-dev.exe'
      New-Item -ItemType Directory -Force -Path $dir | Out-Null
      $installedDev = Join-Path $dir 'ax-dev.exe'
      try { Move-Item -Force $built $installedDev }
      catch { throw "axio: could not write $installedDev ($($_.Exception.Message))" }
    } finally {
      Remove-Item -Recurse -Force $devTmp -ErrorAction SilentlyContinue
    }
    Write-Output "installed ax-dev in $dir"
    Write-Output 'the release axio in that folder was left as it is'
    Write-Output 'next: ax-dev --pick chooses a build; ax-dev runs it'
    return
  }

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
