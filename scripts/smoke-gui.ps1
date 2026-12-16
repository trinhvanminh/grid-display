#!/usr/bin/env pwsh
# End-to-end GUI smoke test for Windows.
#
#   pwsh ./scripts/smoke-gui.ps1
#   $env:GRID_DISPLAY_BIN = "target/release/grid-display.exe"; pwsh ./scripts/smoke-gui.ps1
#
# It starts a local web page, drives the real application with Win32 input, and
# verifies the flows that cannot be covered by the shared core tests:
#   * the transparent overlay window behind the context menu (no black flash),
#   * adding a website through the context menu and prompt,
#   * zooming a cell in and out,
#   * F2 input mode,
#   * mouse, wheel and keyboard input reaching the WebView2 page in input mode,
#   * page zoom shortcuts.
#
# Requirements: PowerShell 7, WebView2, and an unlocked interactive desktop.
# The application is launched with an isolated profile and killed on exit.
# The test uses target/debug by default; pass -Binary or GRID_DISPLAY_BIN to
# exercise another build. Artifacts are kept with -KeepArtifacts.
[CmdletBinding()]
param(
    [string]$Binary = "",
    [switch]$KeepArtifacts
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

Push-Location (Split-Path -Parent $PSScriptRoot)
$repo = (Get-Location).Path

if (-not $IsWindows) {
    Write-Error "This smoke test only runs on Windows."
    exit 1
}
Add-Type -AssemblyName System.Drawing

# ---------------------------------------------------------------------------
# Win32 and HTTP server helpers (compiled once for the whole run).
# ---------------------------------------------------------------------------
if (-not ("SmokeWin" -as [type])) {
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public class SmokeWindow {
    public IntPtr Hwnd;
    public bool Visible;
    public IntPtr Owner;
    public int Left, Top, Right, Bottom;
    public string ClassName = "";
    public string Title = "";
    public long ExStyle;
    public int Width { get { return Right - Left; } }
    public int Height { get { return Bottom - Top; } }
    public override string ToString() {
        return "hwnd=" + Hwnd + " visible=" + Visible + " owner=" + Owner +
            " rect=" + Left + "," + Top + "," + Right + "," + Bottom +
            " class=" + ClassName + " title=" + Title;
    }
}

public class SmokeRect {
    public int X, Y, Width, Height;
    public override string ToString() { return X + "," + Y + " " + Width + "x" + Height; }
}

public static class SmokeWin {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public UIntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public UIntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    public struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT { public uint type; public INPUTUNION u; }

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int count);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref POINT point);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool on);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr hwnd, int index);
    [DllImport("user32.dll")] public static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")] public static extern uint GetPixel(IntPtr dc, int x, int y);

    const uint GW_OWNER = 4;
    const int GWL_EXSTYLE = -20;
    const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    const uint MOUSEEVENTF_LEFTUP = 0x0004;
    const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    const uint MOUSEEVENTF_WHEEL = 0x0800;
    const uint INPUT_KEYBOARD = 1;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint KEYEVENTF_UNICODE = 0x0004;

    public static List<SmokeWindow> List(uint processId) {
        var windows = new List<SmokeWindow>();
        EnumWindows((hwnd, lparam) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != processId) return true;
            RECT rect;
            GetWindowRect(hwnd, out rect);
            var title = new StringBuilder(512);
            GetWindowText(hwnd, title, title.Capacity);
            var cls = new StringBuilder(512);
            GetClassName(hwnd, cls, cls.Capacity);
            windows.Add(new SmokeWindow {
                Hwnd = hwnd,
                Visible = IsWindowVisible(hwnd),
                Owner = GetWindow(hwnd, GW_OWNER),
                Left = rect.Left,
                Top = rect.Top,
                Right = rect.Right,
                Bottom = rect.Bottom,
                ClassName = cls.ToString(),
                Title = title.ToString(),
                ExStyle = GetWindowLongPtr(hwnd, GWL_EXSTYLE).ToInt64(),
            });
            return true;
        }, IntPtr.Zero);
        return windows;
    }

    public static SmokeRect ClientArea(IntPtr hwnd) {
        RECT rect;
        GetClientRect(hwnd, out rect);
        var origin = new POINT { X = 0, Y = 0 };
        ClientToScreen(hwnd, ref origin);
        return new SmokeRect {
            X = origin.X,
            Y = origin.Y,
            Width = Math.Max(1, rect.Right - rect.Left),
            Height = Math.Max(1, rect.Bottom - rect.Top),
        };
    }

    public static void Click(int x, int y, bool right) {
        SetCursorPos(x, y);
        Thread.Sleep(120);
        uint down = right ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN;
        uint up = right ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP;
        mouse_event(down, 0, 0, 0, UIntPtr.Zero);
        Thread.Sleep(30);
        mouse_event(up, 0, 0, 0, UIntPtr.Zero);
    }

    public static void MoveTo(int x, int y) {
        SetCursorPos(x, y);
    }

    public static void Wheel(int delta) {
        mouse_event(MOUSEEVENTF_WHEEL, 0, 0, unchecked((uint)delta), UIntPtr.Zero);
    }

    public static void Key(byte vk) {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        Thread.Sleep(30);
        keybd_event(vk, 0, KEYEVENTF_KEYUP, UIntPtr.Zero);
    }

    public static void KeyDown(byte vk) { keybd_event(vk, 0, 0, UIntPtr.Zero); }
    public static void KeyUp(byte vk) { keybd_event(vk, 0, KEYEVENTF_KEYUP, UIntPtr.Zero); }

    public static void TypeText(string text) {
        foreach (char ch in text) {
            var inputs = new INPUT[2];
            inputs[0].type = INPUT_KEYBOARD;
            inputs[0].u.ki.wScan = ch;
            inputs[0].u.ki.dwFlags = KEYEVENTF_UNICODE;
            inputs[1].type = INPUT_KEYBOARD;
            inputs[1].u.ki.wScan = ch;
            inputs[1].u.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
        }
    }

    public static int[] Pixel(int x, int y) {
        IntPtr dc = GetDC(IntPtr.Zero);
        try {
            uint color = GetPixel(dc, x, y);
            return new int[] { (int)(color & 0xFF), (int)((color >> 8) & 0xFF), (int)((color >> 16) & 0xFF) };
        } finally {
            ReleaseDC(IntPtr.Zero, dc);
        }
    }

    public static bool FindColor(IntPtr scan0, int stride, int width, int height,
        int r, int g, int b, out int foundX, out int foundY) {
        foundX = -1;
        foundY = -1;
        stride = Math.Abs(stride);
        byte[] buffer = new byte[stride * height];
        Marshal.Copy(scan0, buffer, 0, buffer.Length);
        for (int row = 0; row < height; row++) {
            int offset = row * stride;
            for (int col = 0; col < width; col++) {
                int at = offset + col * 4;
                if (buffer[at] == b && buffer[at + 1] == g && buffer[at + 2] == r) {
                    foundX = col;
                    foundY = row;
                    return true;
                }
            }
        }
        return false;
    }
}

public class SmokeServer : IDisposable {
    const string Page = @"<!doctype html><html><head><meta charset=""utf-8""><title>Grid Display Smoke</title><style>html,body{height:100%;margin:0;background:#f4f4f4;font-family:sans-serif}main{display:flex;align-items:center;justify-content:center;height:100%;flex-direction:column}#ok{font-size:28px}</style></head><body><main><h1 id=""ok"">Grid Display smoke page</h1><button id=""btn"">Click me</button><input id=""field"" placeholder=""type here""></main><script>let moves=0;document.addEventListener('mousemove',()=>{if(moves++%5===0)fetch('/move')});document.addEventListener('mousedown',(e)=>fetch('/down?b='+e.button));document.addEventListener('wheel',(e)=>fetch('/wheel?d='+e.deltaY));document.addEventListener('keydown',(e)=>{if(e.key.length===1)fetch('/key?k='+encodeURIComponent(e.key))});document.addEventListener('click',()=>{location.hash='click-'+Date.now()});</script></body></html>";

    TcpListener listener;
    Thread thread;
    volatile bool running = true;
    readonly string logPath;
    readonly object gate = new object();

    public SmokeServer(int port, string logPath) {
        this.logPath = logPath;
        listener = new TcpListener(IPAddress.Loopback, port);
        listener.Start();
        thread = new Thread(Run);
        thread.IsBackground = true;
        thread.Start();
    }

    public int Port { get { return ((IPEndPoint)listener.LocalEndpoint).Port; } }

    void Run() {
        while (running) {
            TcpClient client;
            try { client = listener.AcceptTcpClient(); } catch { break; }
            ThreadPool.QueueUserWorkItem(delegate(object state) { Handle((TcpClient)state); }, client);
        }
    }

    void Handle(TcpClient client) {
        using (client) {
            try {
                client.ReceiveTimeout = 5000;
                NetworkStream stream = client.GetStream();
                var request = new MemoryStream();
                var one = new byte[1];
                int matched = 0;
                while (matched < 4) {
                    int read = stream.Read(one, 0, 1);
                    if (read <= 0) return;
                    request.WriteByte(one[0]);
                    if ((matched == 0 || matched == 2) && one[0] == 13) matched++;
                    else if ((matched == 1 || matched == 3) && one[0] == 10) matched++;
                    else matched = one[0] == 13 ? 1 : 0;
                    if (request.Length > 65536) return;
                }
                string head = Encoding.ASCII.GetString(request.ToArray());
                string firstLine = head.Split('\n')[0].Trim();
                string[] parts = firstLine.Split(' ');
                string path = parts.Length > 1 ? parts[1] : "/";
                lock (gate) { File.AppendAllText(logPath, path + "\n"); }
                byte[] body;
                string type;
                if (path == "/" || path.StartsWith("/index.html")) {
                    body = Encoding.UTF8.GetBytes(Page);
                    type = "text/html; charset=utf-8";
                } else {
                    body = Encoding.UTF8.GetBytes("ok");
                    type = "text/plain; charset=utf-8";
                }
                string response = "HTTP/1.1 200 OK\r\nContent-Type: " + type +
                    "\r\nContent-Length: " + body.Length +
                    "\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
                byte[] responseBytes = Encoding.ASCII.GetBytes(response);
                stream.Write(responseBytes, 0, responseBytes.Length);
                stream.Write(body, 0, body.Length);
                stream.Flush();
            } catch { }
        }
    }

    public void Dispose() {
        running = false;
        try { listener.Stop(); } catch { }
    }
}
"@
}

# ---------------------------------------------------------------------------
# Setup
# ---------------------------------------------------------------------------
if (Get-Process -Name "grid-display" -ErrorAction SilentlyContinue) {
    Write-Error "A grid-display instance is already running; close it first."
    exit 1
}

if (-not $Binary) {
    $Binary = $env:GRID_DISPLAY_BIN
}
if (-not $Binary) {
    $Binary = Join-Path $repo "target/debug/grid-display.exe"
}
if (-not (Test-Path -LiteralPath $Binary)) {
    Write-Host "==> cargo build"
    & cargo build
    if ($LASTEXITCODE -ne 0) { exit 1 }
    if (-not (Test-Path -LiteralPath $Binary)) {
        Write-Error "Binary not found after cargo build: $Binary"
        exit 1
    }
}
$Binary = (Resolve-Path -LiteralPath $Binary).Path

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("grid-display-smoke-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
$appData = Join-Path $tmp "appdata"
$localAppData = Join-Path $tmp "localappdata"
$runLog = Join-Path $tmp "run.log"
$errLog = Join-Path $tmp "run.err.log"
$httpLog = Join-Path $tmp "http.log"
$statePath = Join-Path $appData "GridDisplay/state.json"
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $statePath), $localAppData | Out-Null
New-Item -ItemType File -Force -Path $httpLog | Out-Null

$server = $null
$process = $null

function Stop-Smoke {
    if ($null -ne $process) {
        try { if (-not $process.HasExited) { $process.Kill() } } catch { }
        try { $process.WaitForExit(5000) | Out-Null } catch { }
        $process = $null
    }
    if ($null -ne $server) {
        try { $server.Dispose() } catch { }
        $script:server = $null
    }
}

function Show-Failure([string]$message) {
    Write-Host ""
    Write-Host "FAIL: $message" -ForegroundColor Red
    if (Test-Path -LiteralPath $runLog) {
        Write-Host "--- application log (tail) ---"
        Get-Content -LiteralPath $runLog -Tail 40 -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $httpLog) {
        Write-Host "--- http log (tail) ---"
        Get-Content -LiteralPath $httpLog -Tail 20 -ErrorAction SilentlyContinue
    }
    Write-Host "--- artifacts: $tmp ---"
}

function Read-Log([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return "" }
    try { return [string](Get-Content -LiteralPath $path -Raw -ErrorAction Stop) } catch { return "" }
}

function Get-Mark([string]$path) {
    return (Read-Log $path).Length
}

function Wait-Until([scriptblock]$condition, [string]$label, [double]$timeout = 15) {
    $deadline = [DateTime]::UtcNow.AddSeconds($timeout)
    while ([DateTime]::UtcNow -lt $deadline) {
        $value = & $condition
        if ($value) { return $value }
        Start-Sleep -Milliseconds 100
    }
    throw "timed out waiting for $label"
}

function Clear-Ansi([string]$text) {
    return ($text -replace "$([char]27)\[[0-9;?]*[A-Za-z]", "")
}

function Wait-Log([string]$pattern, [string]$label, [double]$timeout = 20, [int]$mark = 0) {
    $deadline = [DateTime]::UtcNow.AddSeconds($timeout)
    while ([DateTime]::UtcNow -lt $deadline) {
        $text = Read-Log $runLog
        if ($text.Length -gt $mark -and (Clear-Ansi $text.Substring($mark)) -match $pattern) {
            return
        }
        if ($null -ne $process -and $process.HasExited) {
            throw "application exited while waiting for $label"
        }
        Start-Sleep -Milliseconds 100
    }
    throw "timed out waiting for $label"
}

function Shot([int]$x, [int]$y, [int]$width, [int]$height) {
    $bitmap = [System.Drawing.Bitmap]::new($width, $height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($x, $y, 0, 0, [System.Drawing.Size]::new($width, $height))
    } finally {
        $graphics.Dispose()
    }
    return $bitmap
}

function Get-ClientPixel($bitmap, [int]$x, [int]$y) {
    return $bitmap.GetPixel($x - $script:originX, $y - $script:originY)
}

function Find-BitmapColor($bitmap, [int]$r, [int]$g, [int]$b) {
    $width = $bitmap.Width
    $height = $bitmap.Height
    $area = [System.Drawing.Rectangle]::new(0, 0, $width, $height)
    $data = $bitmap.LockBits(
        $area,
        [System.Drawing.Imaging.ImageLockMode]::ReadOnly,
        [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $foundX = 0
        $foundY = 0
        return [SmokeWin]::FindColor(
            $data.Scan0, $data.Stride, $width, $height, $r, $g, $b,
            [ref]$foundX, [ref]$foundY)
    } finally {
        $bitmap.UnlockBits($data)
    }
}

function Assert-EmptyCells([string]$stage) {
    $bitmap = Shot $originX $originY $clientWidth $clientHeight
    try {
        foreach ($point in $emptyPoints) {
            $color = Get-ClientPixel $bitmap $point[0] $point[1]
            if ([Math]::Abs($color.R - 28) -gt 2 -or [Math]::Abs($color.G - 28) -gt 2 -or [Math]::Abs($color.B - 28) -gt 2) {
                throw "${stage}: empty cell at $($point[0]),$($point[1]) is $($color.R),$($color.G),$($color.B), expected 28,28,28"
            }
        }
    } finally {
        $bitmap.Dispose()
    }
}

function Find-Overlay {
    $windows = [SmokeWin]::List([uint32]$process.Id)
    return $windows | Where-Object {
        $_.Owner.ToInt64() -eq $mainHwnd.ToInt64() -and $_.ClassName -eq "Window Class"
    } | Select-Object -First 1
}

function Activate-Main {
    $targetThread = [uint32]0
    [SmokeWin]::GetWindowThreadProcessId($mainHwnd, [ref]$targetThread) | Out-Null
    $currentThread = [SmokeWin]::GetCurrentThreadId()
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        [SmokeWin]::AttachThreadInput($currentThread, $targetThread, $true) | Out-Null
        try {
            [SmokeWin]::BringWindowToTop($mainHwnd) | Out-Null
            [SmokeWin]::SetForegroundWindow($mainHwnd) | Out-Null
        } finally {
            [SmokeWin]::AttachThreadInput($currentThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 150
        if ([SmokeWin]::GetForegroundWindow().ToInt64() -eq $mainHwnd.ToInt64()) {
            return
        }
        # Windows only allows a background process to steal focus after an input event.
        [SmokeWin]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
        [SmokeWin]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    }
    $foreground = [SmokeWin]::GetForegroundWindow()
    throw "could not activate main window (foreground=$foreground, main=$mainHwnd)"
}

function Open-Menu {
    $mark = Get-Mark $runLog
    Activate-Main
    [SmokeWin]::Click($cellPoint[0], $cellPoint[1], $true) | Out-Null
    Wait-Log "overlay page load event.*finished" "the context menu page to load" 25 $mark
    $waited = Wait-Until {
        $overlay = Find-Overlay
        if ($null -ne $overlay -and $overlay.Visible) { return $overlay }
        return $null
    } "the overlay window to become visible" 10
    return $waited
}

# ---------------------------------------------------------------------------
# Run
# ---------------------------------------------------------------------------
$failed = $null
try {
    $server = [SmokeServer]::new(0, $httpLog)
    $url = "http://127.0.0.1:$($server.Port)/"
    Write-Host "==> starting Grid Display against $url"

    $process = Start-Process -FilePath $Binary -PassThru `
        -RedirectStandardOutput $runLog -RedirectStandardError $errLog `
        -Environment @{
            APPDATA = $appData
            LOCALAPPDATA = $localAppData
            RUST_LOG = "grid_display=debug"
        }

    $main = Wait-Until {
        $candidate = [SmokeWin]::List([uint32]$process.Id) | Where-Object { $_.Title -eq "Grid Display" } | Select-Object -First 1
        if ($null -ne $candidate) { return $candidate }
        if ($process.HasExited) { throw "application exited during startup" }
        return $null
    } "the Grid Display window" 40
    $mainHwnd = $main.Hwnd

    # The startup toast lasts 2.4 s; wait it out before sampling pixels.
    Start-Sleep -Seconds 3
    Activate-Main

    $client = [SmokeWin]::ClientArea($mainHwnd)
    $script:originX = $client.X
    $script:originY = $client.Y
    $clientWidth = $client.Width
    $clientHeight = $client.Height
    $cellPoint = @(
        [int]($originX + $clientWidth * 0.75),
        [int]($originY + $clientHeight * 0.75)
    )
    # Keep points inside grid content (below top toolbar) and away from center "+" / hint text.
    $emptyPoints = @(
        @([int]($originX + $clientWidth * 0.08), [int]($originY + $clientHeight * 0.12)),
        @([int]($originX + $clientWidth * 0.60), [int]($originY + $clientHeight * 0.12)),
        @([int]($originX + $clientWidth * 0.08), [int]($originY + $clientHeight * 0.68))
    )

    Write-Host "    client area: $client; overlay click point: $($cellPoint[0]),$($cellPoint[1])"

    $initialOverlay = Find-Overlay
    if ($null -eq $initialOverlay) { throw "the overlay window was not created at startup" }
    if ($initialOverlay.Visible) { throw "the overlay window must start hidden" }

    Write-Host "==> grid chrome paints empty cells"
    Assert-EmptyCells "startup"

    Write-Host "==> context menu uses a transparent overlay above the untouched grid"
    $overlay = Open-Menu
    if ([Math]::Abs($overlay.Left - $originX) -gt 2 -or [Math]::Abs($overlay.Top - $originY) -gt 2 -or
        [Math]::Abs($overlay.Width - $clientWidth) -gt 2 -or [Math]::Abs($overlay.Height - $clientHeight) -gt 2) {
        throw "overlay window ($($overlay.Left),$($overlay.Top) $($overlay.Width)x$($overlay.Height)) does not cover the client area ($originX,$originY ${clientWidth}x${clientHeight})"
    }
    if (($overlay.ExStyle -band 0x8) -ne 0) { throw "the overlay window must not be globally topmost" }

    $painted = Wait-Until {
        $bitmap = Shot $originX $originY $clientWidth $clientHeight
        try {
            return (Find-BitmapColor $bitmap 0 95 170)
        } finally {
            $bitmap.Dispose()
        }
    } "the context menu to paint" 10
    if (-not $painted) { throw "the context menu (selected item colour) was not painted" }

    $darkest = 255
    for ($frame = 0; $frame -lt 20; $frame++) {
        $bitmap = Shot $originX $originY $clientWidth $clientHeight
        try {
            foreach ($point in $emptyPoints) {
                $color = Get-ClientPixel $bitmap $point[0] $point[1]
                $darkest = [Math]::Min($darkest, [Math]::Min($color.R, [Math]::Min($color.G, $color.B)))
            }
        } finally {
            $bitmap.Dispose()
        }
        Start-Sleep -Milliseconds 50
    }
    if ($darkest -lt 26) { throw "the grid flashed dark while the context menu was open (darkest channel $darkest)" }
    Assert-EmptyCells "menu open"

    Write-Host "==> Escape closes the menu and restores the grid"
    $closeMark = Get-Mark $runLog
    [SmokeWin]::Key(0x1B) | Out-Null
    Wait-Log "closing overlay" "the menu to close" 10 $closeMark
    Wait-Until {
        $candidate = Find-Overlay
        if ($null -eq $candidate -or -not $candidate.Visible) { return $true }
        return $false
    } "the overlay window to hide" 10 | Out-Null
    Assert-EmptyCells "menu closed"

    Write-Host "==> add a website through the context menu and prompt"
    $null = Open-Menu
    Start-Sleep -Milliseconds 300
    $promptMark = Get-Mark $runLog
    [SmokeWin]::Key(0x0D) | Out-Null
    Wait-Log 'command.*web' "the Set web address menu command" 10 $promptMark
    Wait-Log "overlay page load event.*finished" "the address prompt to load" 20 $promptMark
    Start-Sleep -Milliseconds 300
    [SmokeWin]::TypeText($url) | Out-Null
    Start-Sleep -Milliseconds 150
    $urlMark = Get-Mark $runLog
    [SmokeWin]::Key(0x0D) | Out-Null

    Wait-Until {
        if (-not (Test-Path -LiteralPath $statePath)) { return $false }
        return (Read-Log $statePath).Contains($url)
    } "state.json to contain $url" 20 | Out-Null
    Wait-Until {
        return (Read-Log $httpLog) -match '(?m)^/\s*$'
    } "the WebView2 page request" 20 | Out-Null
    Wait-Log "page load event.*finished" "the web cell page to load" 25 $urlMark

    $pagePoint = @(
        [int]($originX + $clientWidth * 0.6),
        [int]($originY + $clientHeight * 0.85)
    )
    Wait-Until {
        $bitmap = Shot $originX $originY $clientWidth $clientHeight
        try {
            $color = $bitmap.GetPixel(
                [int]($pagePoint[0] - $originX), [int]($pagePoint[1] - $originY))
            return ($color.R -gt 200 -and $color.G -gt 200 -and $color.B -gt 200)
        } finally {
            $bitmap.Dispose()
        }
    } "the web cell to paint the smoke page" 25 | Out-Null

    Write-Host "==> zoom in by clicking the web cell"
    $zoomMark = Get-Mark $runLog
    [SmokeWin]::Click($cellPoint[0], $cellPoint[1], $false) | Out-Null
    Wait-Log 'zoom=Some\(3\)' "the web cell to zoom" 10 $zoomMark
    Wait-Until {
        $bitmap = Shot $originX $originY $clientWidth $clientHeight
        try {
            # Sample below the top toolbar (toolbar reserves top area).
            $color = $bitmap.GetPixel(30, 70)
            return ($color.R -gt 200 -and $color.G -gt 200 -and $color.B -gt 200)
        } finally {
            $bitmap.Dispose()
        }
    } "the zoomed page to cover the grid area" 20 | Out-Null

    Write-Host "==> F2 input mode forwards input to the page"
    Activate-Main
    $mark = Get-Mark $runLog
    [SmokeWin]::Key(0x71) | Out-Null
    Wait-Log 'input_mode=true' "input mode to turn on" 10 $mark

    $midX = [int]($originX + $clientWidth / 2)
    $midY = [int]($originY + $clientHeight / 2)
    $httpMark = Get-Mark $httpLog
    for ($step = 0; $step -lt 12; $step++) {
        [SmokeWin]::MoveTo($midX + $step * 3, $midY + $step * 2) | Out-Null
        Start-Sleep -Milliseconds 25
    }
    Wait-Until {
        $text = Read-Log $httpLog
        return ($text.Length -gt $httpMark -and $text.Substring([int]$httpMark) -match '(?m)^/move')
    } "mouse move request" 10 | Out-Null

    $httpMark = Get-Mark $httpLog
    [SmokeWin]::Click($midX, $midY, $false) | Out-Null
    Wait-Until {
        $text = Read-Log $httpLog
        return ($text.Length -gt $httpMark -and $text.Substring($httpMark) -match '(?m)^/down\?b=0')
    } "mouse down request" 10 | Out-Null

    $httpMark = Get-Mark $httpLog
    [SmokeWin]::Wheel(-120) | Out-Null
    Wait-Until {
        $text = Read-Log $httpLog
        return ($text.Length -gt $httpMark -and $text.Substring($httpMark) -match '(?m)^/wheel\?d=')
    } "wheel request" 10 | Out-Null

    $httpMark = Get-Mark $httpLog
    [SmokeWin]::TypeText("z") | Out-Null
    Wait-Until {
        $text = Read-Log $httpLog
        return ($text.Length -gt $httpMark -and $text.Substring($httpMark) -match '(?m)^/key\?k=z')
    } "key request" 10 | Out-Null

    Write-Host "==> page zoom shortcuts"
    Activate-Main
    $mark = Get-Mark $runLog
    [SmokeWin]::KeyDown(0x11)
    [SmokeWin]::Key(0xBB)
    [SmokeWin]::KeyUp(0x11)
    Wait-Log 'web view zoom changed.*zoom=1\.1' "Ctrl+= page zoom" 10 $mark

    $mark = Get-Mark $runLog
    [SmokeWin]::KeyDown(0x11)
    [SmokeWin]::Key(0x30)
    [SmokeWin]::KeyUp(0x11)
    Wait-Log 'web view zoom changed.*zoom=1\.0' "Ctrl+0 page zoom reset" 10 $mark

    $mark = Get-Mark $runLog
    [SmokeWin]::KeyDown(0x11)
    [SmokeWin]::Key(0xBD)
    [SmokeWin]::KeyUp(0x11)
    Wait-Log 'web view zoom changed.*zoom=0\.9' "Ctrl+- page zoom out" 10 $mark

    $mark = Get-Mark $runLog
    [SmokeWin]::KeyDown(0x11)
    [SmokeWin]::Key(0x30)
    [SmokeWin]::KeyUp(0x11)
    Wait-Log 'web view zoom changed.*zoom=1\.0' "Ctrl+0 page zoom reset" 10 $mark

    Write-Host "==> leave input mode and zoom out"
    Activate-Main
    $mark = Get-Mark $runLog
    [SmokeWin]::Key(0x71) | Out-Null
    Wait-Log 'input_mode=false' "input mode to turn off" 10 $mark

    $mark = Get-Mark $runLog
    [SmokeWin]::Key(0x1B) | Out-Null
    Wait-Log 'zoom=None' "Escape to leave zoom" 10 $mark

    Write-Host "==> repeated menu opens never flash the grid"
    for ($round = 1; $round -le 4; $round++) {
        $null = Open-Menu
        $worst = 255
        for ($frame = 0; $frame -lt 12; $frame++) {
            $bitmap = Shot $originX $originY $clientWidth $clientHeight
            try {
                foreach ($point in $emptyPoints) {
                    $color = Get-ClientPixel $bitmap $point[0] $point[1]
                    $worst = [Math]::Min($worst, [Math]::Min($color.R, [Math]::Min($color.G, $color.B)))
                }
            } finally {
                $bitmap.Dispose()
            }
            Start-Sleep -Milliseconds 50
        }
        if ($worst -lt 26) { throw "round $round flashed dark (darkest channel $worst)" }
        $mark = Get-Mark $runLog
        [SmokeWin]::Key(0x1B) | Out-Null
        Wait-Log "closing overlay" "round $round to close" 10 $mark
        Start-Sleep -Milliseconds 300
    }

    $errors = Read-Log $runLog | Select-String -Pattern "\bERROR\b" -AllMatches
    if ($errors) { throw "the application logged an error: $($errors[0].Line)" }

    Write-Host ""
    Write-Host "PASS: overlay, menu, prompt, website, zoom, F2, page zoom and page input work." -ForegroundColor Green
} catch {
    $failed = $_.Exception.Message
    Show-Failure $failed
} finally {
    Stop-Smoke
    Pop-Location
    if (-not $KeepArtifacts) {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    } else {
        Write-Host "Artifacts kept in: $tmp"
    }
}

if ($failed) { exit 1 }
exit 0
