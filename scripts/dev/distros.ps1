<#
.SYNOPSIS
  Work with several Linux distributions on this PC through WSL2 (hardware-accelerated, no VM tool needed).

.DESCRIPTION
  EdgePane sends shell scripts to Linux servers, so it is worth running them on more than one distribution.
  WSL2 runs every distribution in a lightweight Hyper-V virtual machine and installs vendor images from
  Microsoft's own catalogue. All of them share one Linux kernel, so this does not prove SELinux (see below).

  scripts\dev\distros.ps1 list
  scripts\dev\distros.ps1 install  [name ...]      # default: the six in the table below
  scripts\dev\distros.ps1 shell    <name>          # an interactive root shell
  scripts\dev\distros.ps1 run      <name> <command>
  scripts\dev\distros.ps1 all      <command>       # the same command in every installed distribution
  scripts\dev\distros.ps1 stop     [name]          # stop one distribution, or all of them
  scripts\dev\distros.ps1 remove   <name>          # DELETES the distribution and everything in it (asks first)

  Short names: alma10, alma9, fedora, debian, arch, suse, ubuntu.

  Real SELinux needs its own kernel: use a Hyper-V virtual machine (it needs administrator rights and a restart).
  Nothing here changes Windows features.
#>
[CmdletBinding()]
param(
  [Parameter(Position = 0)] [ValidateSet('list', 'install', 'shell', 'run', 'all', 'stop', 'remove')] [string] $Action = 'list',
  [Parameter(Position = 1, ValueFromRemainingArguments = $true)] [string[]] $Rest
)

$ErrorActionPreference = 'Stop'

# short name -> WSL distribution name, package manager, family
$Distros = [ordered]@{
  alma10 = @{ Name = 'AlmaLinux-10';       Pm = 'dnf';     Note = 'RHEL 10 family (same family as the Rocky 10 CI job)' }
  alma9  = @{ Name = 'AlmaLinux-9';        Pm = 'dnf';     Note = 'RHEL 9 family' }
  fedora = @{ Name = 'FedoraLinux-45';     Pm = 'dnf';     Note = 'newest packages' }
  debian = @{ Name = 'Debian';             Pm = 'apt-get'; Note = 'dash as /bin/sh' }
  arch   = @{ Name = 'archlinux';          Pm = 'pacman';  Note = 'what Omarchy is built on' }
  suse   = @{ Name = 'openSUSE-Leap-16.1'; Pm = 'zypper';  Note = 'zypper' }
  ubuntu = @{ Name = 'Ubuntu';             Pm = 'apt-get'; Note = 'the default distribution' }
}
$Default = 'alma10', 'alma9', 'fedora', 'debian', 'arch', 'suse'

function Resolve-Distro([string] $n) {
  if ($Distros.Contains($n)) { return $Distros[$n].Name }
  $hit = $Distros.Values | Where-Object { $_.Name -ieq $n } | Select-Object -First 1
  if ($hit) { return $hit.Name }
  throw "Unknown distribution '$n'. Use one of: $($Distros.Keys -join ', ')"
}

function Get-Installed {
  # wsl.exe prints UTF-16; strip the NULs
  wsl.exe --list --quiet 2>$null | ForEach-Object { ($_ -replace "`0", '').Trim() } | Where-Object { $_ }
}

function Invoke-InDistro([string] $name, [string] $command) {
  wsl.exe -d $name -u root -e sh -c $command
}

switch ($Action) {
  'list' {
    $have = @(Get-Installed)
    wsl.exe --list --verbose 2>$null | ForEach-Object { ($_ -replace "`0", '') } | Where-Object { $_.Trim() }
    Write-Host ''
    foreach ($k in $Distros.Keys) {
      $d = $Distros[$k]
      '{0,-8} {1,-20} {2,-9} {3,-10} {4}' -f $k, $d.Name, $d.Pm, $(if ($have -contains $d.Name) { 'installed' } else { 'not installed' }), $d.Note
    }
  }
  'install' {
    $want = if ($Rest) { $Rest } else { $Default }
    $have = @(Get-Installed)
    foreach ($k in $want) {
      $n = Resolve-Distro $k
      if ($have -contains $n) { Write-Host "$n is already installed"; continue }
      Write-Host "Installing $n (downloaded from the vendor through Microsoft's WSL catalogue) ..."
      wsl.exe --install $n --no-launch
      if ($LASTEXITCODE -ne 0) { Write-Warning "$n failed with exit code $LASTEXITCODE" }
    }
  }
  'shell' {
    if (-not $Rest) { throw 'Usage: distros.ps1 shell <name>' }
    wsl.exe -d (Resolve-Distro $Rest[0]) -u root
  }
  'run' {
    if ($Rest.Count -lt 2) { throw 'Usage: distros.ps1 run <name> <command>' }
    Invoke-InDistro (Resolve-Distro $Rest[0]) ($Rest[1..($Rest.Count - 1)] -join ' ')
  }
  'all' {
    if (-not $Rest) { throw 'Usage: distros.ps1 all <command>' }
    $cmd = $Rest -join ' '
    $have = @(Get-Installed)
    foreach ($k in $Distros.Keys) {
      $n = $Distros[$k].Name
      if ($have -notcontains $n) { continue }
      Write-Host "=== $n"
      Invoke-InDistro $n $cmd
    }
  }
  'stop' {
    if ($Rest) { wsl.exe --terminate (Resolve-Distro $Rest[0]) } else { Write-Host 'Stopping every distribution (this does not stop other WSL tools you are using elsewhere).'; foreach ($n in Get-Installed) { wsl.exe --terminate $n } }
  }
  'remove' {
    if (-not $Rest) { throw 'Usage: distros.ps1 remove <name>' }
    $n = Resolve-Distro $Rest[0]
    $answer = Read-Host "This deletes '$n' and everything inside it. Type the name to confirm"
    if ($answer -ne $n) { Write-Host 'Nothing removed.'; return }
    wsl.exe --unregister $n
  }
}
