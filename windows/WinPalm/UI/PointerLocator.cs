using System.Drawing.Drawing2D;
using WinPalm.Services;

namespace WinPalm.UI;

/// A single click-through ring that briefly pulses around the cursor when a
/// connected phone triggers "Find pointer".
internal sealed class PointerLocator : Form
{
  private const int CanvasSize = 176;
  private readonly System.Windows.Forms.Timer timer = new() { Interval = 16 };
  private readonly System.Diagnostics.Stopwatch clock = new();
  private bool reduceMotion;
  private float dpiScale = 1f;
  private double radius = 36;
  private double opacity = 1;

  protected override bool ShowWithoutActivation => true;

  protected override CreateParams CreateParams
  {
    get
    {
      var value = base.CreateParams;
      // WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW
      value.ExStyle |= 0x00080000 | 0x00000020 | 0x08000000 | 0x00000008 | 0x00000080;
      return value;
    }
  }

  protected override void WndProc(ref Message m)
  {
    if (m.Msg == 0x0084) // WM_NCHITTEST -> HTTRANSPARENT
    {
      m.Result = -1;
      return;
    }
    base.WndProc(ref m);
  }

  internal PointerLocator()
  {
    AutoScaleMode = AutoScaleMode.None;
    FormBorderStyle = FormBorderStyle.None;
    ShowInTaskbar = false;
    TopMost = true;
    StartPosition = FormStartPosition.Manual;
    Size = new Size(CanvasSize, CanvasSize);
    BackColor = Color.FromArgb(1, 1, 1);
    TransparencyKey = Color.FromArgb(1, 1, 1);
    SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint, true);
    timer.Tick += (_, _) => Step();
  }

  internal void Pulse()
  {
    if (IsDisposed) return;
    reduceMotion = !SystemInformation.UIEffectsEnabled;
    radius = reduceMotion ? 36 : 78;
    opacity = 1;
    CenterOnCursor();
    ApplyOpacity();
    if (!Visible) Show();
    else Invalidate();
    clock.Restart();
    timer.Start();
  }

  internal void Stop()
  {
    if (IsDisposed) return;
    timer.Stop();
    if (Visible) Hide();
  }

  private void Step()
  {
    var elapsed = clock.Elapsed.TotalSeconds;
    if (elapsed >= 1.3)
    {
      timer.Stop();
      Hide();
      return;
    }
    CenterOnCursor();
    if (!reduceMotion)
    {
      var remaining = Math.Max(0, 1 - elapsed / 0.4);
      radius = 36 + 42 * remaining * remaining;
    }
    opacity = elapsed > 1.0 ? Math.Max(0, (1.3 - elapsed) / 0.3) : 1.0;
    ApplyOpacity();
    Invalidate();
  }

  private void ApplyOpacity()
  {
    if (Math.Abs(Opacity - opacity) > 0.01) Opacity = opacity;
  }

  private void CenterOnCursor()
  {
    var cursor = Cursor.Position;
    var scale = Win32.DpiScaleAt(cursor);
    var edge = Math.Max(32, (int)Math.Ceiling(CanvasSize * scale));
    if (Math.Abs(dpiScale - scale) > 0.01f || Width != edge || Height != edge)
    {
      dpiScale = scale;
      Size = new Size(edge, edge);
    }
    var x = cursor.X - Width / 2;
    var y = cursor.Y - Height / 2;
    if (Left != x || Top != y) Location = new Point(x, y);
  }

  protected override void OnPaint(PaintEventArgs e)
  {
    var g = e.Graphics;
    g.Clear(TransparencyKey);
    g.SmoothingMode = SmoothingMode.AntiAlias;
    var half = Width / 2f;
    var r = (float)(radius * dpiScale);
    var rect = new RectangleF(half - r, half - r, r * 2, r * 2);
    // Contrasting edges keep the orange visible on both light and dark content.
    using var black = new Pen(Color.FromArgb(192, 0, 0, 0), 12f * dpiScale);
    using var white = new Pen(Color.White, 9f * dpiScale);
    using var orange = new Pen(Color.FromArgb(255, 255, 149, 0), 6f * dpiScale);
    g.DrawEllipse(black, rect);
    g.DrawEllipse(white, rect);
    g.DrawEllipse(orange, rect);
  }

  protected override void Dispose(bool disposing)
  {
    if (disposing) timer.Dispose();
    base.Dispose(disposing);
  }
}
