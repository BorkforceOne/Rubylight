# Sets a package up on a throw-away Windows machine and checks who may open the devices of the
# drivers it brings: SYSTEM, which the Rubylight service runs as, and administrators. A standard
# account signed in at the PC may not. The host has to answer, and a repair has to leave the devices
# the same. The settings of an earlier version stay, and the launcher finds the port.
# rust-windows.yml runs it after the package is built. It installs drivers, trusts the certificate
# setup signs them with and adds an account, so it runs on GitHub's own machines only.
#
# Those machines have no graphics card, so setup refuses to install there. The package is unpacked
# with setup's --extract instead, and setup's --repair sets the drivers up as an installation does.
# The optional USB driver comes from the package's own script, run as SYSTEM as setup runs it.
param(
    [string] $Setup,
    # A published setup to start from, so that $Setup takes its place.
    [string] $From,
    # Set by the script itself, for the part that runs as SYSTEM: a JSON file with the devices to
    # open and the programs to run, and the file the results go to.
    [string] $AsSystem,
    [string] $Out
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

public static class DeviceAccess
{
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern int CM_Get_Device_Interface_List_SizeW(out int length, ref Guid device, string id, int flags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern int CM_Get_Device_Interface_ListW(ref Guid device, string id, char[] buffer, int length, int flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateFileW(string path, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool LogonUserW(string user, string domain, string password, int type, int provider, out SafeAccessTokenHandle token);

    [StructLayout(LayoutKind.Sequential)]
    struct DeviceInfo { public int Size; public Guid Class; public int Instance; public IntPtr Reserved; }
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern IntPtr SetupDiCreateDeviceInfoList(IntPtr deviceClass, IntPtr window);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiOpenDeviceInfoW(IntPtr set, string id, IntPtr window, int flags, ref DeviceInfo device);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr set, ref DeviceInfo device, int property, byte[] value, int length);
    [DllImport("setupapi.dll")]
    static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);

    // The paths of the running devices that offer this interface.
    public static string[] Paths(Guid device)
    {
        int length;
        int result = CM_Get_Device_Interface_List_SizeW(out length, ref device, null, 0);
        if (result != 0) throw new InvalidOperationException("listing the devices failed: " + result);
        char[] buffer = new char[length];
        result = CM_Get_Device_Interface_ListW(ref device, null, buffer, length, 0);
        if (result != 0) throw new InvalidOperationException("listing the devices failed: " + result);
        return new string(buffer).Split(new char[] { '\0' }, StringSplitOptions.RemoveEmptyEntries);
    }

    // 0 when the device opened (and was closed again), otherwise the Windows error.
    public static int Open(string path, uint access)
    {
        IntPtr handle = CreateFileW(path, access, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
        if (handle == new IntPtr(-1)) return Marshal.GetLastWin32Error();
        CloseHandle(handle);
        return 0;
    }

    // Open as a standard account signed in at the PC.
    public static int OpenAs(string user, string password, string path, uint access)
    {
        SafeAccessTokenHandle token;
        // 2: signed in at the PC, not over the network.
        if (!LogonUserW(user, ".", password, 2, 0, out token)) throw new Win32Exception();
        using (token)
        {
            int result = -1;
            WindowsIdentity.RunImpersonated(token, delegate
            {
                using (WindowsIdentity identity = WindowsIdentity.GetCurrent())
                {
                    WindowsPrincipal who = new WindowsPrincipal(identity);
                    if (!who.IsInRole(new SecurityIdentifier(WellKnownSidType.InteractiveSid, null)))
                        throw new InvalidOperationException("the account is not signed in at the PC");
                    if (who.IsInRole(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null)))
                        throw new InvalidOperationException("the account is an administrator");
                }
                result = Open(path, access);
            });
            return result;
        }
    }

    // Records an access list for a device, for its next start.
    public static void SetList(string id, string list)
    {
        IntPtr set = SetupDiCreateDeviceInfoList(IntPtr.Zero, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new Win32Exception();
        try
        {
            DeviceInfo device = new DeviceInfo();
            device.Size = Marshal.SizeOf(typeof(DeviceInfo));
            if (!SetupDiOpenDeviceInfoW(set, id, IntPtr.Zero, 0, ref device)) throw new Win32Exception();
            byte[] value = Encoding.Unicode.GetBytes(list + "\0");
            // 0x18: SPDRP_SECURITY_SDS.
            if (!SetupDiSetDeviceRegistryPropertyW(set, ref device, 0x18, value, value.Length)) throw new Win32Exception();
        }
        finally { SetupDiDestroyDeviceInfoList(set); }
    }
}
'@

# Read and write, each alone, and neither: every way to open a device needs a right on it.
$accesses = [ordered]@{
    'read and write' = [uint32]3221225472
    'read'           = [uint32]2147483648
    'write'          = [uint32]1073741824
    'query'          = [uint32]0
}
$denied = 5

if ($AsSystem) {
    if (-not [Security.Principal.WindowsIdentity]::GetCurrent().IsSystem) { throw 'this part runs as SYSTEM' }
    # What a program writes to its error output isn't a failure of this script.
    $ErrorActionPreference = 'Continue'
    $request = Get-Content -LiteralPath $AsSystem -Raw | ConvertFrom-Json
    $opens = @(foreach ($path in $request.Opens) {
        @{ Path = $path; Error = [DeviceAccess]::Open($path, [uint32]3221225472) }
    })
    $runs = @(foreach ($run in $request.Runs) {
        $arguments = @($run.Arguments)
        $output = & $run.Program @arguments 2>&1 | Out-String
        @{ Program = $run.Program; ExitCode = $LASTEXITCODE; Output = $output }
    })
    ConvertTo-Json @{ Opens = $opens; Runs = $runs } -Depth 4 | Set-Content -LiteralPath "$Out.part" -Encoding utf8
    Move-Item -LiteralPath "$Out.part" $Out -Force
    exit 0
}

if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'this check changes the PC it runs on: it runs on GitHub''s throw-away machines only'
}
$work = Join-Path $env:RUNNER_TEMP 'check-installed'
New-Item -ItemType Directory -Force $work | Out-Null

$devices = @(
    @{ Name = 'virtual input device'; Hardware = 'Root\RubylightVirtualGamepad'; Interface = [guid]'b8a3e710-4f2d-4c91-9a18-6e2f5b841a01' }
    @{ Name = 'USB driver'; Hardware = 'ROOT\USBIP_WIN2\UDE'; Interface = [guid]'b4030c06-dc5f-4fcc-87eb-e5515a0935c0' }
)
$usbEntry = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1'
$usbClient = Join-Path $env:ProgramFiles 'USBip\usbip.exe'

$install = Join-Path $env:ProgramFiles 'Rubylight'
$settings = Join-Path $env:ProgramData 'Butterpollo\config\sunshine.conf'
$portFile = Join-Path $env:ProgramData 'Butterpollo\config\port.conf'
$setting = 'sunshine_name = check-installed'
# The paired devices and the key, under names of their own, one of them in a folder.
$own = @{ file_state = 'check-devices.json'; pkey = 'check/own.pem' }
$ownFiles = @($own.Values | ForEach-Object { Join-Path (Split-Path $settings) $_ })

function Invoke-Setup([string] $exe, [string[]] $arguments, [int[]] $ok) {
    "== $(Split-Path -Leaf $exe) $($arguments -join ' ')"
    $started = Get-Date
    $run = Start-Process -FilePath $exe -ArgumentList $arguments -Wait -PassThru
    "exit code $($run.ExitCode) after $([int]((Get-Date) - $started).TotalSeconds) s"
    if ($run.ExitCode -in $ok) { return }
    Get-ChildItem $env:TEMP -Filter 'butterpollo-setup-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1 |
        ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 120 }
    throw "$(Split-Path -Leaf $exe) $($arguments -join ' ') failed"
}
function Get-RubylightService {
    $name = (Get-ItemProperty 'HKLM:\SOFTWARE\Rubylight' -Name ServiceName -ErrorAction SilentlyContinue).ServiceName
    if ($name -ne 'RubylightService') { $name = 'ApolloService' }
    Get-CimInstance Win32_Service -Filter "Name='$name'"
}
# Puts the package of a setup in place, as the service that is there or a new one, and has its own
# setup repair the installation.
function Install-Package([string] $exe) {
    $service = Get-RubylightService
    if ($service) { Stop-Service $service.Name -Force }
    Invoke-Setup $exe @('--extract', "`"$install`"") @(0)
    if (-not $service) { & (Join-Path $install 'service.ps1') -Action Install }
    Repair-Install
}
function Repair-Install {
    # 3010: done, but Windows must restart, which the checks below would show.
    Invoke-Setup (Join-Path $install 'butterpollo-setup.exe') @('--repair', '--quiet') @(0, 3010)
}
function Assert-HostAnswers {
    $deadline = (Get-Date).AddSeconds(90)
    do {
        $info = (& curl.exe -s --max-time 5 http://127.0.0.1:47989/serverinfo) -join ' '
        if ($info -match '<RustHostVersion>([^<]+)</RustHostVersion>') { "the host answers: $($Matches[1])"; return }
        Start-Sleep -Seconds 2
    } until ((Get-Date) -gt $deadline)
    throw "the host does not answer; its service is $((Get-RubylightService).State)"
}
function Get-Paths($device) {
    $deadline = (Get-Date).AddSeconds(30)
    do {
        $paths = [DeviceAccess]::Paths($device.Interface)
        if ($paths.Count) { return $paths }
        Start-Sleep -Milliseconds 500
    } until ((Get-Date) -gt $deadline)
    Get-PnpDevice | Where-Object { $_.HardwareID -contains $device.Hardware } | Format-List InstanceId, Status, Problem | Out-Host
    throw "Windows did not start the $($device.Name)"
}
# Opens devices and runs programs as SYSTEM: a one-shot task, as in elevated.ps1.
function Invoke-AsSystem([string[]] $opens = @(), [object[]] $runs = @()) {
    $list = Join-Path $work 'system.json'
    $results = Join-Path $work 'system-results.json'
    Remove-Item $results -ErrorAction SilentlyContinue
    ConvertTo-Json @{ Opens = @($opens); Runs = @($runs) } -Depth 4 | Set-Content -LiteralPath $list -Encoding utf8
    $task = 'RubylightCheckInstalled'
    $command = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File $PSCommandPath -AsSystem $list -Out $results"
    if ($command.Length -gt 261 -or "$PSCommandPath$list" -match '\s') { throw "the task's command line does not fit: $command" }
    schtasks /Create /TN $task /TR $command /SC ONCE /ST 23:59 /RU SYSTEM /RL HIGHEST /F | Out-Null
    if ($LASTEXITCODE) { throw 'the SYSTEM task could not be made' }
    schtasks /Run /TN $task | Out-Null
    $deadline = (Get-Date).AddSeconds($(if ($runs) { 300 } else { 90 }))
    while (-not (Test-Path -LiteralPath $results) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    schtasks /Delete /TN $task /F | Out-Null
    if (-not (Test-Path -LiteralPath $results)) { throw 'the SYSTEM task gave no result' }
    Get-Content -LiteralPath $results -Raw | ConvertFrom-Json
}
function Install-UsbDriver {
    '== installing the USB driver'
    $script = Join-Path $install 'drivers\usbip\install.ps1'
    $run = (Invoke-AsSystem -runs @(@{ Program = 'powershell.exe'; Arguments = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $script) })).Runs[0]
    $run.Output
    if ($run.ExitCode -notin 0, 3010) {
        Get-ChildItem "$env:ProgramData\Butterpollo\config\logs\Rubylight-usbip-install-*.log" | ForEach-Object {
            "== end of $($_.Name)"
            Get-Content -LiteralPath $_.FullName -Tail 60
        }
        throw "the USB driver was not installed ($($run.ExitCode))"
    }
    # What setup goes by to know its own copy.
    Get-ItemProperty -LiteralPath $usbEntry | Format-List 'DisplayVersion', 'InstallLocation', 'Inno Setup:*' | Out-String
}
# The driver's own task, which detaches all devices as Windows shuts down. It runs as LOCAL SERVICE.
function Get-ShutdownTaskResult {
    $task = 'USBip Detach All On Reboot Or Shutdown'
    $before = (Get-ScheduledTaskInfo -TaskName $task).LastRunTime
    Start-ScheduledTask -TaskName $task
    $deadline = (Get-Date).AddSeconds(45)
    do {
        Start-Sleep -Seconds 1
        $info = Get-ScheduledTaskInfo -TaskName $task
        # 0x41301: still running.
    } until (($info.LastRunTime -ne $before -and $info.LastTaskResult -ne 267009) -or (Get-Date) -gt $deadline)
    $info.LastTaskResult
}
function Open-AsStandard($device) {
    [DeviceAccess]::OpenAs($user, $password, @(Get-Paths $device)[0], $accesses['read and write'])
}
function Assert-Access([string] $when) {
    "== who may open the devices, $when"
    $wrong = @()
    foreach ($device in $devices) {
        $paths = @(Get-Paths $device)
        foreach ($path in $paths) {
            $admin = [DeviceAccess]::Open($path, $accesses['read and write'])
            "$($device.Name): administrator $admin"
            if ($admin -ne 0) { $wrong += "$($device.Name): an administrator gets error $admin" }
            # A name behind the device's own path is the same device.
            foreach ($name in $path, "$path\check") {
                foreach ($access in $accesses.GetEnumerator()) {
                    $standard = [DeviceAccess]::OpenAs($user, $password, $name, $access.Value)
                    "$($device.Name): standard account, $($access.Key)$(if ($name -ne $path) { ', name behind the path' }): $standard"
                    if ($standard -ne $denied) { $wrong += "$($device.Name): a standard account gets $standard instead of $denied ($($access.Key))" }
                }
            }
        }
        foreach ($result in (Invoke-AsSystem -opens $paths).Opens) {
            "$($device.Name): SYSTEM $($result.Error)"
            if ($result.Error -ne 0) { $wrong += "$($device.Name): SYSTEM gets error $($result.Error)" }
        }
    }
    # The driver's client, run as the host runs it.
    $client = (Invoke-AsSystem -runs @(@{ Program = $usbClient; Arguments = @('port') })).Runs[0]
    "USB driver: usbip.exe port as SYSTEM $($client.ExitCode) $("$($client.Output)".Trim())"
    if ($client.ExitCode -ne 0) { $wrong += "usbip.exe fails as SYSTEM with $($client.ExitCode)" }
    $task = Get-ShutdownTaskResult
    "USB driver: its shutdown task $task"
    if ($task -ne 0) { $wrong += "the USB driver's shutdown task gives $task" }
    # The settings are for administrators; the port is for the launcher.
    if (@(Get-Content -LiteralPath $settings) -notcontains $setting) { $wrong += 'the settings did not stay' }
    $files = @{ $settings = $denied; $portFile = 0; (Join-Path (Split-Path $settings) 'credentials\cakey.pem') = $denied }
    foreach ($file in $ownFiles) { $files[$file] = $denied }
    foreach ($file in $files.GetEnumerator()) {
        $standard = [DeviceAccess]::OpenAs($user, $password, $file.Key, $accesses['read'])
        "$(Split-Path -Leaf $file.Key): standard account, read: $standard"
        if ($standard -ne $file.Value) { $wrong += "$($file.Key): a standard account gets $standard instead of $($file.Value)" }
    }
    $standard = [DeviceAccess]::OpenAs($user, $password, $portFile, $accesses['write'])
    "$(Split-Path -Leaf $portFile): standard account, write: $standard"
    if ($standard -ne $denied) { $wrong += "$portFile`: a standard account gets $standard instead of $denied for writing" }
    if ($wrong) { throw "$when`: $($wrong -join '; ')" }
}

# A standard account: in Users, nothing else.
$user = 'rubylight-check'
$password = "$([guid]::NewGuid())-Aa1"
net user $user $password /add /y | Out-Null
if ($LASTEXITCODE) { throw 'the standard account could not be made' }
$sid = ([Security.Principal.NTAccount]"$env:COMPUTERNAME\$user").Translate([Security.Principal.SecurityIdentifier]).Value

Install-Package $(if ($From) { $From } else { $Setup })
Install-UsbDriver
# Settings to keep, with the rights of the folder they are in.
Assert-HostAnswers
New-Item -ItemType Directory -Force (Split-Path (Join-Path (Split-Path $settings) $own.pkey)) | Out-Null
Set-Content -LiteralPath (Join-Path (Split-Path $settings) $own.file_state) -Value '{}' -Encoding ascii
Copy-Item -LiteralPath (Join-Path (Split-Path $settings) 'credentials\cakey.pem') (Join-Path (Split-Path $settings) $own.pkey)
Set-Content -LiteralPath $settings -Value (@($setting) + @($own.GetEnumerator() | ForEach-Object { "$($_.Key) = $($_.Value)" })) -Encoding ascii
foreach ($file in @($settings) + $ownFiles) {
    icacls $file /reset /Q | Out-Host
    # The refusals below count only if the account could read the file before.
    $standard = [DeviceAccess]::OpenAs($user, $password, $file, $accesses['read'])
    if ($standard -ne 0) { throw "$file`: unexpected result $standard for a standard account while preparing the check" }
}
"the USB driver's shutdown task as it was installed: $(Get-ShutdownTaskResult)"
Install-Package $Setup
Assert-HostAnswers
Assert-Access $(if ($From) { 'after an update' } else { 'after an installation' })

# Gives the standard account access to a device by name, and checks that it has it.
function Grant-Standard($device) {
    $id = @(Get-PnpDevice | Where-Object { $_.HardwareID -contains $device.Hardware })[0].InstanceId
    [DeviceAccess]::SetList($id, "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;UD)(A;;GRGW;;;$sid)")
    pnputil /restart-device $id | Out-Host
    if ($LASTEXITCODE) { throw "the $($device.Name) did not restart ($LASTEXITCODE)" }
    $named = Open-AsStandard $device
    "$($device.Name): an account its list names $named"
    if ($named -ne 0) { throw "the $($device.Name) gives error $named to an account its list names, so this check proves nothing" }
}

# The refusals above count only if the same account does open a device that names it. That is also
# the device a repair has to put right.
$service = Get-RubylightService
Stop-Service $service.Name -Force
foreach ($device in $devices) { Grant-Standard $device }

# A USB driver somebody else installed stays as it is: neither the repair nor the host limits it.
$installer = (Get-ItemProperty -LiteralPath $usbEntry).'Inno Setup: User'
Set-ItemProperty -LiteralPath $usbEntry -Name 'Inno Setup: User' -Value 'somebody'
Start-Service $service.Name
Assert-HostAnswers
Repair-Install
$theirs = Open-AsStandard $devices[1]
"USB driver: a copy somebody else installed, after a repair $theirs"
if ($theirs -ne 0) { throw "a USB driver somebody else installed was changed: its account gets $theirs" }

Set-ItemProperty -LiteralPath $usbEntry -Name 'Inno Setup: User' -Value $installer
Repair-Install
Assert-HostAnswers
Assert-Access 'after a repair'

# Without setup: the installed service's own host limits the USB driver as it starts. A test host
# never does, so this also shows that the host knows it is the installed one.
Stop-Service $service.Name -Force
Grant-Standard $devices[1]
Start-Service $service.Name
Assert-HostAnswers
$deadline = (Get-Date).AddSeconds(60)
do {
    Start-Sleep -Seconds 2
    $limited = Open-AsStandard $devices[1]
} until ($limited -eq $denied -or (Get-Date) -gt $deadline)
"USB driver: standard account after a start of the service alone $limited"
if ($limited -ne $denied) { throw "the installed service's host did not limit the USB driver: a standard account gets $limited" }
Assert-Access 'after a start of the service'
'only the accounts that should can open the devices, and the host answers'
