using System.Text.Json;
using WinPalm.Services;
namespace WinPalm.UI;

internal sealed class ApprovalWindow : Form
{
  private readonly ulong requestId;
  private readonly string deviceName;
  private readonly string model;
  private readonly string address;
  private bool answered;
  private readonly bool screenRequest;
  private readonly bool remembered;
  private readonly Action<ulong, bool>? response;
  private readonly Func<bool>? mayGrant;
  private readonly int stackIndex;
  private readonly PalmButton denyButton, allowButton;
  private bool grantRefused;
  private const string RefusedCaption = "Use this PC’s own mouse, touchpad or keyboard to allow access. You can let paired devices approve in WinPalm → Devices.";
  private string Prompt => screenRequest ? $"Allow \"{deviceName}\" to view this PC's screen?" : $"Allow \"{deviceName}\" to control this PC?";
  private string Detail => screenRequest
      ? $"{(string.IsNullOrWhiteSpace(model) ? "Device" : model)} at {address}. Only approve a device you recognize. {(remembered ? "This paired device stays allowed until you revoke access in Devices." : "Access lasts for this connection only.")} This request expires after one minute."
      : $"{(string.IsNullOrWhiteSpace(model) ? "Device" : model)} at {address} is requesting access. Only allow devices you recognize.";

  protected override bool ShowWithoutActivation => true;
  protected override CreateParams CreateParams
  {
    get
    {
      var value = base.CreateParams;
      value.ExStyle |= 0x08000088; // WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW
      return value;
    }
  }

  internal ApprovalWindow(JsonElement request, int stackIndex = 0, bool screenRequest = false, Action<ulong, bool>? response = null, Func<bool>? mayGrant = null)
  {
    this.stackIndex = stackIndex;
    this.mayGrant = mayGrant;
    this.screenRequest = screenRequest;
    this.response = response;
    requestId = request.GetProperty("id").GetUInt64();
    deviceName = request.GetProperty("deviceName").GetString() ?? "New device";
    model = request.TryGetProperty("model", out var m) ? m.GetString() ?? "" : "";
    address = request.GetProperty("address").GetString() ?? "";
    remembered = request.TryGetProperty("remembered", out var rem) && rem.ValueKind == JsonValueKind.True;

    Text = screenRequest ? "WinPalm · Screen mirroring request" : "WinPalm · Pairing request";
    FormBorderStyle = FormBorderStyle.None;
    ShowInTaskbar = false;
    TopMost = true;
    KeyPreview = true;
    AutoScaleMode = AutoScaleMode.None;
    BackColor = Theme.Surface;
    ForeColor = Theme.Text;
    Font = Theme.Font(9.75f);
    SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.ResizeRedraw, true);

    var width = Theme.Px(392);
    var pad = Theme.Px(18);
    var textX = pad + Theme.Px(42) + Theme.Px(12);
    var textW = width - textX - pad;

    var prompt = Prompt;
    var detail = Detail;
    var promptH = Theme.MeasureText(prompt, Theme.Font(11f, true), textW).Height;
    var detailH = Theme.MeasureText(detail, Theme.Font(9f), textW).Height;
    var contentBottom = pad + Theme.Px(20) + promptH + Theme.Px(4) + detailH;
    var btnY = Math.Max(pad + Theme.Px(52), contentBottom) + Theme.Px(16);

    denyButton = new PalmButton("Don't allow", () => Answer(false), ButtonTone.Secondary, compact: true) { BackColor = Theme.Surface };
    allowButton = new PalmButton(screenRequest ? "Allow screen mirroring" : "Allow device", () => Answer(true), ButtonTone.Primary, IconKind.Check, compact: true) { BackColor = Theme.Surface };
    denyButton.PerformAutoSize();
    allowButton.PerformAutoSize();
    allowButton.Location = new Point(width - pad - allowButton.Width, btnY);
    denyButton.Location = new Point(allowButton.Left - Theme.Px(8) - denyButton.Width, btnY);
    Controls.Add(denyButton);
    Controls.Add(allowButton);

    ClientSize = new Size(width, btnY + allowButton.Height + pad);
    StartPosition = FormStartPosition.Manual;
    Location = Origin();

    HandleCreated += (_, _) => Theme.ApplyWindowChrome(this, Theme.Surface, roundCorners: true);
    KeyDown += (_, e) => { if (e.KeyCode == Keys.Escape) { e.Handled = true; Answer(false); } };
    MouseDown += (_, e) => { if (e.Button == MouseButtons.Left) Win32.DragWindow(Handle); };
    FormClosing += (_, _) => { if (!answered) Answer(false); };
  }

  private int TextWidth => Width - (Theme.Px(18) + Theme.Px(42) + Theme.Px(12)) - Theme.Px(18);

  private Point Origin()
  {
    var area = (Screen.PrimaryScreen ?? Screen.AllScreens.FirstOrDefault())?.WorkingArea ?? new Rectangle(0, 0, 1280, 720);
    var (x, y) = LayoutMath.ClampOverlayOrigin(area.Left, area.Top, area.Right, area.Bottom, Width, Height, Theme.Px(20), stackIndex, Theme.Px(18));
    return new Point(x, y);
  }

  private void ShowRefusedCaption()
  {
    if (grantRefused) return;
    grantRefused = true;
    var grow = Theme.MeasureText(RefusedCaption, Theme.Font(9f), TextWidth).Height + Theme.Px(8);
    denyButton.Top += grow;
    allowButton.Top += grow;
    ClientSize = new Size(ClientSize.Width, ClientSize.Height + grow);
    Location = Origin();
    Invalidate();
  }

  protected override void OnPaint(PaintEventArgs e)
  {
    var g = e.Graphics;
    g.Clear(Theme.Surface);
    g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;

    Theme.PaintCardFrame(g, ClientRectangle, Theme.PxF(12f), Theme.Surface, Theme.Surface, Theme.AccentBorder);
    using (var topWash = new System.Drawing.Drawing2D.LinearGradientBrush(new RectangleF(0, 0, Width, Theme.PxF(64f)), Color.FromArgb(26, Theme.Accent), Color.FromArgb(0, Theme.Accent), System.Drawing.Drawing2D.LinearGradientMode.Vertical) { WrapMode = System.Drawing.Drawing2D.WrapMode.TileFlipXY })
      g.FillRectangle(topWash, 1, 1, Width - 2, Theme.Px(60));

    var pad = Theme.Px(18);
    var iconSize = Theme.PxF(42f);
    Icons.DrawBrandMark(g, new RectangleF(pad, pad + Theme.Px(2), iconSize, iconSize));

    var textX = pad + (int)iconSize + Theme.Px(12);
    var textW = Width - textX - pad;
    var y = pad;

    Theme.DrawText(g, screenRequest ? "SCREEN MIRRORING REQUEST" : "PAIRING REQUEST", Theme.Font(7.75f, true), new Rectangle(textX, y, textW, Theme.Px(16)), Theme.Accent, TextFormatFlags.Left | TextFormatFlags.SingleLine);
    y += Theme.Px(18);

    var prompt = Prompt;
    var pFont = Theme.Font(11f, true);
    var pSize = Theme.MeasureText(prompt, pFont, textW);
    Theme.DrawText(g, prompt, pFont, new Rectangle(textX, y, textW, pSize.Height + 2), Theme.Text);
    y += pSize.Height + Theme.Px(4);

    var detail = Detail;
    var detailH = Theme.MeasureText(detail, Theme.Font(9f), textW).Height;
    Theme.DrawText(g, detail, Theme.Font(9f), new Rectangle(textX, y, textW, detailH + 2), Theme.Muted);
    if (grantRefused)
    {
      y += detailH + Theme.Px(8);
      Theme.DrawText(g, RefusedCaption, Theme.Font(9f), new Rectangle(textX, y, textW, Height - y - pad), Theme.Muted);
    }
  }

  private void Answer(bool allow)
  {
    if (answered) return;
    if (allow && mayGrant is not null && !mayGrant())
    {
      ShowRefusedCaption();
      return;
    }
    answered = true;
    if (response is not null) response(requestId, allow);
    else CoreBridge.TryCall(new { op = "approve", id = requestId, allow });
    Close();
  }
  internal void End() { answered = true; Close(); }
}
