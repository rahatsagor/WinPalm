namespace WinPalm.Services;

/// Tells input from this PC's own devices apart from the events WinPalm
/// generates for a phone, so a phone cannot approve itself.
internal sealed class InputOrigin : IMessageFilter
{
  private static long marker;
  private static bool currentIsFromWinPalm;

  internal static ulong Marker
  {
    get
    {
      var cached = Volatile.Read(ref marker);
      if (cached != 0) return unchecked((ulong)cached);
      try
      {
        var value = CoreBridge.Call(new { op = "inputEventMarker" });
        if (value.ValueKind == System.Text.Json.JsonValueKind.Number && value.TryGetUInt64(out var parsed) && parsed != 0)
        {
          Interlocked.CompareExchange(ref marker, unchecked((long)parsed), 0);
          return parsed;
        }
      }
      catch (Exception error) when (error is InvalidOperationException or DllNotFoundException or EntryPointNotFoundException)
      {
        Diagnostics.Record(error);
      }
      return InputOriginPolicy.DefaultMarker;
    }
  }

  internal static bool IsFromWinPalm(nuint extraInfo) => InputOriginPolicy.IsFromWinPalm(extraInfo, Marker);

  internal static bool CurrentIsFromWinPalm =>
    currentIsFromWinPalm || IsFromWinPalm(Win32.GetMessageExtraInfo());

  internal static bool MayGrant(bool allowDeviceApprovals) =>
    InputOriginPolicy.MayGrant(allowDeviceApprovals, CurrentIsFromWinPalm);

  public bool PreFilterMessage(ref Message m)
  {
    // Track the extra info of the most recent keyboard or mouse message so
    // button clicks / key presses synthesized by WinPalm remain attributed
    // even when WinForms dispatches them indirectly.
    if (InputOriginPolicy.TracksInputMessage(m.Msg))
      currentIsFromWinPalm = IsFromWinPalm(Win32.GetMessageExtraInfo());
    return false;
  }
}
