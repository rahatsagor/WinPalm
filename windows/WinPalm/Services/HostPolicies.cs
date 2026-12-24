namespace WinPalm.Services;

/// Pure policy logic for deciding whether input came from WinPalm itself and
/// whether a local approval or security toggle may be turned on.
internal static class InputOriginPolicy
{
  internal const ulong DefaultMarker = 0x57504c4dUL; // "WPLM"

  internal static bool IsFromWinPalm(nuint extraInfo, ulong marker) =>
    extraInfo != 0 && (ulong)extraInfo == marker;

  internal static bool MayGrant(bool allowDeviceApprovals, bool currentIsFromWinPalm) =>
    allowDeviceApprovals || !currentIsFromWinPalm;

  internal static bool TracksInputMessage(int msg) =>
    msg is 0x0100 or 0x0101 or 0x0104 or 0x0105 // WM_KEY/SYSKEY DOWN/UP (excludes synthesized WM_CHAR/WM_SYSCHAR)
      or (>= 0x0201 and <= 0x020D)              // mouse button events (excludes WM_MOUSEMOVE 0x0200)
      or 0x00A1 or 0x00A2 or 0x00A4 or 0x00A5   // WM_NC*BUTTON DOWN/UP
      or 0x0246 or 0x0247;                      // WM_POINTERDOWN / UP
}

/// Pure geometry helpers for moving windows between displays, shared with
/// cross-platform unit tests.
internal static class WindowLayout
{
  internal readonly record struct RectI(int Left, int Top, int Right, int Bottom)
  {
    internal int Width => Right - Left;
    internal int Height => Bottom - Top;
    internal bool IsEmpty => Width <= 0 || Height <= 0;
  }

  internal static (int X, int Y) CenteredPosition(int width, int height, RectI area) =>
    (area.Left + Math.Max(0, (area.Width - width) / 2), area.Top + Math.Max(0, (area.Height - height) / 2));

  internal static int? CurrentDisplayIndex(RectI frame, IReadOnlyList<RectI> bounds)
  {
    int? bestIndex = null;
    long bestArea = 0;
    for (var i = 0; i < bounds.Count; i++)
    {
      var display = bounds[i];
      var left = Math.Max(frame.Left, display.Left);
      var top = Math.Max(frame.Top, display.Top);
      var right = Math.Min(frame.Right, display.Right);
      var bottom = Math.Min(frame.Bottom, display.Bottom);
      if (right <= left || bottom <= top) continue;
      var area = (long)(right - left) * (bottom - top);
      if (area > bestArea) { bestArea = area; bestIndex = i; }
    }
    return bestIndex;
  }

  /// Computes a destination rectangle centered in the target working area,
  /// clamped so the window fits cleanly when moving to a smaller display.
  internal static RectI ComputeMoveBounds(RectI current, RectI targetUsable)
  {
    var width = Math.Clamp(current.Width, 1, Math.Max(1, targetUsable.Width));
    var height = Math.Clamp(current.Height, 1, Math.Max(1, targetUsable.Height));
    var (x, y) = CenteredPosition(width, height, targetUsable);
    return new(x, y, x + width, y + height);
  }
}

/// Shared speech message formatter so tests can verify wording cross-platform.
internal static class SpeechMessages
{
  internal static string UnsupportedLanguage(string requested, string installed)
  {
    var label = string.IsNullOrWhiteSpace(requested) ? "this language" : requested.Trim();
    return $"This PC can't transcribe {label} offline, and WinPalm doesn't send speech anywhere else. "
      + $"Install an offline speech language for {label} in Windows Settings → Time & language → Speech, or use the microphone on your phone's keyboard."
      + (string.IsNullOrWhiteSpace(installed) ? "" : " " + installed);
  }
}
