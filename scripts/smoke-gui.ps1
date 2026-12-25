# GUI smoke test: launch outside workspace, capture via EnumWindows+PrintWindow
# (manual BMP, no System.Drawing), convert with Pillow; test X-hide + show-restore.
$ErrorActionPreference = 'Stop'
$dst = 'C:\Users\DDF\sc-test'
$bmp1 = 'D:\mt-tool\strata-console-rs\smoke-gui-1.bmp'
$bmp2 = 'D:\mt-tool\strata-console-rs\smoke-gui-2.bmp'
$png1 = 'D:\mt-tool\strata-console-rs\smoke-gui-1.png'
$png2 = 'D:\mt-tool\strata-console-rs\smoke-gui-2.png'

$src = @"
using System;
using System.Runtime.InteropServices;
public class WinUtil {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hWnd, IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleBitmap(IntPtr hdc, int nWidth, int nHeight);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr hbm);
    [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr hdc, int x, int y, int cx, int cy, IntPtr hdcSrc, int rop, uint rasterOp);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint nFlags);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr ho);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern int GetDIBits(IntPtr hdc, IntPtr hbmp, uint start, uint cLines, int[] bits, ref BITMAPINFOHEADER bmi, uint usage);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct BITMAPINFOHEADER {
        public int biSize; public int biWidth; public int biHeight;
        public ushort biPlanes; public ushort biBitCount;
        public int biCompression; public int biSizeImage;
        public int biXPelsPerMeter; public int biYPelsPerMeter;
        public int biClrUsed; public int biClrImportant;
    }

    public static IntPtr FindBest(uint pid) {
        IntPtr best = IntPtr.Zero; int bestArea = 0;
        EnumWindows((h, l) => {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p != pid || !IsWindowVisible(h)) return true;
            RECT r; GetWindowRect(h, out r);
            int w = r.Right - r.Left; int area = w * (r.Bottom - r.Top);
            if (w > 200 && area > bestArea) { bestArea = area; best = h; }
            return true;
        }, IntPtr.Zero);
        return best;
    }

    public static bool CaptureBmp(IntPtr hwnd, string path) {
        RECT r; GetWindowRect(hwnd, out r);
        int w = r.Right - r.Left, h = r.Bottom - r.Top;
        if (w <= 0 || h <= 0) return false;
        IntPtr hdcSrc = GetDC(IntPtr.Zero);
        IntPtr hdc = CreateCompatibleDC(hdcSrc);
        IntPtr hbmp = CreateCompatibleBitmap(hdcSrc, w, h);
        SelectObject(hdc, hbmp);
        BitBlt(hdc, 0, 0, w, h, hdcSrc, 0, 0x00FF0043);
        bool ok = PrintWindow(hwnd, hdc, 2);
        BITMAPINFOHEADER bmi = new BITMAPINFOHEADER();
        bmi.biSize = 40; bmi.biWidth = w; bmi.biHeight = -h;
        bmi.biPlanes = 1; bmi.biBitCount = 32; bmi.biCompression = 0;
        int[] bits = new int[w * h];
        GetDIBits(hdc, hbmp, 0, (uint)h, bits, ref bmi, 0);
        using (var fs = new System.IO.FileStream(path, System.IO.FileMode.Create))
        using (var bw = new System.IO.BinaryWriter(fs)) {
            bw.Write((byte)66); bw.Write((byte)77);
            bw.Write(54 + w * h * 4);
            bw.Write((ushort)0); bw.Write((ushort)0);
            bw.Write(54);
            bw.Write(40); bw.Write(w); bw.Write(-h);
            bw.Write((ushort)1); bw.Write((ushort)32);
            bw.Write(0); bw.Write(w * h * 4);
            bw.Write(0); bw.Write(0); bw.Write(0); bw.Write(0);
            foreach (var px in bits) bw.Write(px);
        }
        DeleteObject(hbmp); DeleteDC(hdc); ReleaseDC(IntPtr.Zero, hdcSrc);
        return ok;
    }
}
"@
Add-Type -TypeDefinition $src

function Convert-BmpToPng([string]$bmp, [string]$png) {
    python -c "from PIL import Image; Image.open(r'$bmp').save(r'$png')"
}

# 1. launch
$p = Start-Process -FilePath "$dst\strata-console.exe" -WorkingDirectory $dst -PassThru
Start-Sleep -Seconds 7
"launched pid=$($p.Id) title='$($p.MainWindowTitle)'"

# 2. find window + capture
$win = [WinUtil]::FindBest([uint32]$p.Id)
"window hwnd=$win"
if ($win -ne [IntPtr]::Zero) {
    $r = New-Object WinUtil+RECT
    [WinUtil]::GetWindowRect($win, [ref]$r) | Out-Null
    "window rect: $($r.Left),$($r.Top) size=$($r.Right-$r.Left)x$($r.Bottom-$r.Top)"
    $ok = [WinUtil]::CaptureBmp($win, $bmp1)
    "capture1 ok=$ok"
    if ($ok) { Convert-BmpToPng $bmp1 $png1; "png1 saved" }
} else {
    "NO visible window found"
}

# 3. X-button hide test (CloseMainWindow -> hide to tray, not exit)
$p.CloseMainWindow() | Out-Null
Start-Sleep -Seconds 2
$alive = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
$win2 = [WinUtil]::FindBest([uint32]$p.Id)
"after X: alive=$($null -ne $alive) visible_window=$win2"

# 4. second instance -> show signal -> window reappears
$p2 = Start-Process -FilePath "$dst\strata-console.exe" -WorkingDirectory $dst -PassThru
$exited = $p2.WaitForExit(8000)
"second instance exited=$exited code=$($p2.ExitCode)"
Start-Sleep -Seconds 2
$win3 = [WinUtil]::FindBest([uint32]$p.Id)
"after show: visible_window=$win3"
if ($win3 -ne [IntPtr]::Zero) {
    $ok = [WinUtil]::CaptureBmp($win3, $bmp2)
    "capture2 ok=$ok"
    if ($ok) { Convert-BmpToPng $bmp2 $png2; "png2 saved" }
}

"first instance pid=$($p.Id) alive=$((Get-Process -Id $p.Id -ErrorAction SilentlyContinue) -ne $null)"