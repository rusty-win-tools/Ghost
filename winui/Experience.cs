using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Relative(int X, int Y);
    private sealed record Metadata(string Kind, Relative Min, Relative Max, string? Id = null, string? Name = null);
    private sealed record Timing([property: JsonPropertyName("move_ds")] int Move,
        [property: JsonPropertyName("pause_ds")] int Pause, int Zoom);
    private sealed record Clip(string? Image, Timing Timing, int Frames);
    private sealed record Step(string App, string Class, string Note, string Caption, Relative At, Metadata? Control, Clip Clip);
    private sealed record Draft(string Title, Step[] Steps, int Selected, bool Dirty, bool Media);
    private readonly JsonSerializerOptions options = new() { PropertyNameCaseInsensitive = true };
    private readonly TextBox title = Input("Walkthrough title", 80), app = Input("Executable name (.exe)", 128);
    private readonly TextBox windowClass = Input("Window class", 160), prompt = Input("Prompt", 140);
    private readonly NumberBox x = Number("X (%)", 0, 100, 50), y = Number("Y (%)", 0, 100, 50);
    private readonly TextBlock location = Caption("Local draft"), metadata = Note(""), attached = Caption("");
    private readonly Button pointOnly = new() { Content = "Use point only" };
    private readonly ComboBox stepPicker = new(), clipPicker = new();
    private readonly Grid stage = new() { Background = new SolidColorBrush(Colors.DarkSlateGray) };
    private readonly Canvas overlay = new() { IsHitTestVisible = false };
    private readonly Image still = new() { Stretch = Stretch.Uniform, IsHitTestVisible = false };
    private readonly ProgressRing loading = new() { Height = 36, Width = 36, IsHitTestVisible = false };
    private readonly StackPanel editorSide = new() { Spacing = 10 };
    private readonly TextBlock rehearsalText = Note(""), instructions = Note("");
    private readonly Grid editor = new(), rehearsal = new();
    private readonly TextBlock timeline = Caption(""), movieStatus = Note("");
    private readonly Image frame = new() { Stretch = Stretch.Uniform };
    private readonly Slider scrub = new() { Minimum = 0, StepFrequency = 1 };
    private readonly CheckBox captions = new() { Content = "Show my typed prompts" };
    private readonly NumberBox move = Number("Move (s)", 0.3, 4, 1.2), pause = Number("Pause (s)", 0.5, 12, 1.8);
    private readonly Slider zoom = new() { Header = "Zoom (%)", Minimum = 100, Maximum = 300, StepFrequency = 5, Value = 180 };
    private readonly TextBox movieName = Input("Movie name", 100);
    private readonly ComboBox format = new() { Header = "Movie format", ItemsSource = new[] { "MP4", "AVI" }, SelectedIndex = 0 };
    private readonly ProgressBar progress = new() { Minimum = 0, Maximum = 1 };
    private readonly Button cancel = new() { Content = "Cancel operation", IsEnabled = false };
    private readonly Button skip = new() { Content = "Skip", IsEnabled = false }, stop = new() { Content = "Stop", IsEnabled = false };
    private Draft? draft;
    private string? guidePath;
    private WriteableBitmap? photo;
    private bool busy, filling, practicing, exporting, cancelling, rendering;
    private int page, practiceIndex, skipped, frameRevision, stillRevision;
    private uint? pointer;
    private int[]? down;
    private long pressed;
    private Step? Selected => draft is { Steps.Length: > 0 } d ? d.Steps[d.Selected] : null;
    private int Index => draft?.Selected ?? 0;
    private Step? VisibleStep => practicing && draft != null ? draft.Steps[practiceIndex] : Selected;
    private static TextBox Input(string label, int max) => new() { Header = label, MaxLength = max };
    private static TextBlock Note(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };
    private static NumberBox Number(string label, double min, double max, double value) => new()
    {
        Header = label, Minimum = min, Maximum = max, Value = value, Width = 118,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact, SmallChange = 0.1
    };
    private static int Scaled(NumberBox box, int factor) => double.IsFinite(box.Value)
        ? (int)Math.Round(box.Value * factor) : throw new InvalidOperationException($"Enter {box.Header}.");

    private static StackPanel Strip(params UIElement[] controls)
    {
        var bar = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var c in controls) bar.Children.Add(c);
        return bar;
    }

    private static Grid Pane(FrameworkElement above, FrameworkElement body, FrameworkElement below)
    {
        var grid = new Grid { RowSpacing = 10 };
        grid.RowDefinitions.Add(new() { Height = GridLength.Auto });
        grid.RowDefinitions.Add(new());
        grid.RowDefinitions.Add(new() { Height = GridLength.Auto });
        Grid.SetRow(body, 1);
        Grid.SetRow(below, 2);
        grid.Children.Add(above);
        grid.Children.Add(body);
        grid.Children.Add(below);
        return grid;
    }

    private static Grid Split(FrameworkElement left, StackPanel right)
    {
        var grid = new Grid { ColumnSpacing = 14 };
        grid.ColumnDefinitions.Add(new());
        grid.ColumnDefinitions.Add(new() { Width = new GridLength(306) });
        var side = Card(new ScrollViewer { Content = right });
        side.Padding = new(14);
        Grid.SetColumn(side, 1);
        grid.Children.Add(left);
        grid.Children.Add(side);
        return grid;
    }

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewGhost;
        WireCommands();
        CanClosePreviewAsync = async () =>
        {
            StopMovie();
            if (desktopActive)
            {
                RequestStop();
                Notify("Stopping desktop guidance. Review the result before closing.");
                return false;
            }
            if (busy || exporting || pointer != null) { Notify("Finish or cancel the current operation first."); return false; }
            return await Discard();
        };
        foreach (var picker in new[] { stepPicker, clipPicker })
        {
            picker.HorizontalAlignment = HorizontalAlignment.Stretch;
            picker.PlaceholderText = "No steps yet";
            AutomationProperties.SetName(picker, "Select a step");
            picker.SelectionChanged += async (_, _) =>
            {
                int index = picker.SelectedIndex;
                if (filling || index < 0 || index == Index) return;
                if (busy || exporting || desktopActive || FieldChanges() || TimingChanges())
                {
                    picker.SelectedIndex = Index;
                    Notify("Apply the current fields or finish the active operation first.");
                    return;
                }
                await GuardAsync(() => Change(new { op = "select", index }));
            };
        }
        stage.Children.Add(still);
        stage.Children.Add(overlay);
        stage.Children.Add(loading);
        stage.SizeChanged += (_, _) => Paint();
        stage.PointerPressed += Press;
        stage.PointerMoved += Drag;
        stage.PointerReleased += Release;
        stage.PointerCanceled += (_, _) => pointer = null;
        stage.PointerCaptureLost += (_, _) => pointer = null;
        AutomationProperties.SetName(stage, "Client-area target surface");
        x.ValueChanged += (_, _) => { if (!filling) Paint(); };
        y.ValueChanged += (_, _) => { if (!filling) Paint(); };
        pointOnly.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (await ConfirmAsync("Use only the saved point?", "This removes the recorded control ID, label and bounds from the draft.", "Remove control"))
                await StepCommand("point_only");
        });
        var tools = Strip(ActionButton("Earlier", () => MoveBy(-1)), ActionButton("Later", () => MoveBy(1)),
            ActionButton("Duplicate", () => StepCommand("duplicate")), ActionButton("Delete", Delete));
        var left = Pane(new StackPanel { Spacing = 9, Children = { location, stepPicker,
            new ScrollViewer { Content = tools, HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollMode = ScrollMode.Disabled } } }, editor,
            Note("Click or drag the ring to position a point within the client area, without title bars or borders. Desktop guidance requires separate review."));
        foreach (var c in new UIElement[]
        {
            title, app, windowClass, prompt, Strip(x, y), metadata, pointOnly,
            Strip(ActionButton("Apply", () => Apply(false), true), ActionButton("Append step", () => Apply(true))),
            Strip(ActionButton("Reset fields", ResetFields), ActionButton("Re-record…", () => DesktopSession("replace"))),
            Heading("Reference still"), attached, Strip(ActionButton("Add images…", Attach), ActionButton("Use previous", () => StepCommand("reuse"))),
            ActionButton("Detach image", () => StepCommand("detach")),
            Note("Use a PNG or JPEG that you have reviewed for private information. Images and movie timing are session-only.")
        }) editorSide.Children.Add(c);
        AddPage("Walkthrough", "\uE8EF", Split(left, editorSide), () => Show(0),
            Strip(ActionButton("Record…", () => DesktopSession("append")), ActionButton("Play…", () => DesktopSession("play")),
                ActionButton("New", New), ActionButton("Open", Open), ActionButton("Save as", Save, true)));
        skip.Click += async (_, _) => await GuardAsync(() => Advance(true));
        stop.Click += async (_, _) => await GuardAsync(() => StopPractice("Rehearsal stopped."));
        AddPage("Rehearse", "\uE768", Pane(rehearsalText, rehearsal, instructions), () => Show(1),
            Strip(ActionButton("Start", StartPractice, true), skip, stop));
        AddPage("Demo video", "\uE714", Studio(), () => Show(2));
        AddPage("Desktop guidance", "\uE7C8", DesktopPage(), () => Show(3));
    }

    private async Task Show(int index)
    {
        if (desktopActive && index != 3) { GoTo(3); return; }
        if (exporting && index != 2) { GoTo(2); return; }
        StopMovie();
        page = index;
        practicing = skip.IsEnabled = stop.IsEnabled = false;
        frameRevision++;
        if (stage.Parent is Grid old) old.Children.Remove(stage);
        if (index < 2) (index == 0 ? editor : rehearsal).Children.Add(stage);
        if (index == 1)
        {
            rehearsalText.Text = "Practice inside Ghost";
            instructions.Text = "Start to follow the guide on this canvas only. Nothing opens, clicks or records outside Ghost.";
        }
        if (draft == null && !busy) await Change(new { op = "state" });
        else if (!busy && !exporting && !desktopActive) await ShowImage();
    }

    private bool FieldChanges()
    {
        if (draft == null) return false;
        var s = Selected;
        return title.Text != draft.Title || app.Text != (s?.App ?? "") || windowClass.Text != (s?.Class ?? "") ||
            prompt.Text != (s?.Note ?? "") || !double.IsFinite(x.Value) || !double.IsFinite(y.Value) ||
            Scaled(x, 10000) != (s?.At.X ?? 500000) || Scaled(y, 10000) != (s?.At.Y ?? 500000);
    }

    private bool TimingChanges() => Selected is { } step && (!double.IsFinite(move.Value) || !double.IsFinite(pause.Value)
        || Scaled(move, 10) != step.Clip.Timing.Move || Scaled(pause, 10) != step.Clip.Timing.Pause
        || (int)zoom.Value != step.Clip.Timing.Zoom);

    private void ResetTiming()
    {
        move.Value = (Selected?.Clip.Timing.Move ?? 12) / 10.0;
        pause.Value = (Selected?.Clip.Timing.Pause ?? 18) / 10.0;
        zoom.Value = Selected?.Clip.Timing.Zoom ?? 180;
    }

    private async Task<bool> Discard() => draft is not { Dirty: true } && draft is not { Media: true } && !FieldChanges() && !TimingChanges() && captions.IsChecked != true
        || await ConfirmAsync("Discard the draft?", "Unsaved guide edits, reference images and session-only movie settings will be lost.", "Discard");

    private async Task Change(object request, bool keepTiming = false, bool keepPlayhead = false)
    {
        if (busy || exporting || desktopActive) throw new InvalidOperationException("Finish or cancel the current operation.");
        if (!keepPlayhead) StopMovie();
        frameRevision++;
        busy = loading.IsActive = true;
        EnableEditing(false, keepPlayhead);
        try
        {
            draft = (await CallAsync(request)).Deserialize<Draft>(options) ?? throw new InvalidOperationException("Guide unavailable.");
            filling = true;
            var s = Selected;
            foreach (var picker in new[] { stepPicker, clipPicker })
            {
                picker.ItemsSource = draft.Steps.Select((item, i) => picker == stepPicker
                    ? $"{i + 1:00}   {item.App}  •  {item.Caption}"
                    : $"{i + 1:00}   {item.Clip.Frames / 30.0:0.0} s   •   {item.Clip.Image ?? "Needs image"}   •   {item.Caption}").ToArray();
                picker.SelectedIndex = s == null ? -1 : Index;
            }
            UpdateLocation();
            title.Text = draft.Title;
            app.Text = s?.App ?? "";
            windowClass.Text = s?.Class ?? "";
            prompt.Text = s?.Note ?? "";
            x.Value = (s?.At.X ?? 500000) / 10000.0;
            y.Value = (s?.At.Y ?? 500000) / 10000.0;
            var control = s?.Control;
            pointOnly.Visibility = ShowIf(control != null);
            app.IsReadOnly = windowClass.IsReadOnly = control != null;
            x.IsEnabled = y.IsEnabled = control == null;
            metadata.Text = control == null ? "Point target • percentage of the client area"
                : $"{control.Kind} • ID: {control.Id ?? "—"} • Label: {control.Name ?? "—"}";
            attached.Text = s?.Clip.Image ?? "No image attached";
            if (!keepTiming) ResetTiming();
            scrub.Maximum = Math.Max(1, TotalFrames - 1);
            if (!keepPlayhead)
            {
                previewFrom = StartFrame(Index);
                scrub.Value = Math.Min(scrub.Maximum, previewFrom.Value + (s?.Clip.Timing.Move ?? 0) * 3);
            }
            UpdatePlayhead();
            filling = false;
            if (!keepPlayhead || page != 2) await ShowImage();
        }
        finally { filling = busy = loading.IsActive = false; EnableEditing(true); }
    }

    private void UpdateLocation()
    {
        if (draft == null) return;
        location.Text = $"{(draft.Dirty ? "● Unsaved   ·   " : "")}{draft.Steps.Length} steps   ·   " +
            $"{draft.Steps.Count(i => i.Clip.Image != null)} stills   ·   {System.IO.Path.GetFileName(guidePath) ?? "Local draft"}";
        ToolTipService.SetToolTip(location, guidePath ?? "Not saved yet");
    }

    private async Task New()
    {
        if (!await Discard()) return;
        await Change(new { op = "new", discard = true });
        guidePath = null;
        UpdateLocation();
        captions.IsChecked = false;
        GoTo(0);
    }

    private async Task Open()
    {
        if (await OpenFileAsync(".ghost") is string path) await ReviewGhost([path]);
    }

    private async Task Save()
    {
        RequireApplied();
        if (Selected == null) throw new InvalidOperationException("Add a step before saving.");
        var path = await SaveFileAsync(System.IO.Path.GetFileNameWithoutExtension(guidePath) ?? "Walkthrough", ".ghost");
        if (path == null) return;
        bool replace = File.Exists(path);
        if (replace && new FileInfo(path).Length > 0 && !await ConfirmAsync("Replace this guide?", path, "Replace")) return;
        await Change(new { op = "save", path, replace });
        guidePath = path;
        UpdateLocation();
        Notify("Guide saved. Images and timings stay in this session.", InfoBarSeverity.Success);
    }

    private Task Apply(bool append)
    {
        if (append && TimingChanges()) throw new InvalidOperationException("Apply or reset the current step's movie timing first.");
        int? index = append || Selected == null ? null : Index;
        return Change(new
        {
            op = "apply", index, title = title.Text.Trim(), app = app.Text.Trim(), @class = windowClass.Text.Trim(),
            note = prompt.Text, at = new { x = Scaled(x, 10000), y = Scaled(y, 10000) }
        }, keepTiming: TimingChanges());
    }

    private void RequireApplied(bool applyingTiming = false)
    {
        if (busy || exporting || desktopActive || pointer != null) throw new InvalidOperationException("Finish or cancel the current operation.");
        if (FieldChanges()) throw new InvalidOperationException("Apply your walkthrough edits first.");
        if (!applyingTiming && TimingChanges()) throw new InvalidOperationException("Apply or reset the current step's movie timing first.");
    }

    private Task StepCommand(string op)
    {
        RequireApplied();
        return Change(new { op, index = Index, confirmed = true });
    }

    private Task MoveBy(int delta)
    {
        RequireApplied();
        int to = Index + delta;
        if (draft == null || to < 0 || to >= draft.Steps.Length) throw new InvalidOperationException("No step in that direction.");
        return Change(new { op = "move", index = Index, to });
    }

    private async Task Delete()
    {
        if (Selected != null && await ConfirmAsync("Delete this step?", "Its attached image and timing will also be removed from this position.", "Delete"))
            await StepCommand("delete");
    }

    private static WriteableBitmap Bitmap(JsonElement data)
    {
        var bitmap = new WriteableBitmap(data.GetProperty("width").GetInt32(), data.GetProperty("height").GetInt32());
        using var stream = bitmap.PixelBuffer.AsStream();
        stream.Write(data.GetProperty("pixels").GetBytesFromBase64());
        bitmap.Invalidate();
        return bitmap;
    }

    private async Task ShowImage()
    {
        int revision = ++stillRevision;
        if (page == 3) { ShowReview(); return; }
        if (page == 2)
        {
            frame.Source = null;
            if (Selected?.Clip.Image != null) await RenderFrame();
            return;
        }
        photo = null;
        still.Source = null;
        overlay.Children.Clear();
        if (VisibleStep?.Clip.Image != null && (page == 0 || practicing))
        {
            var data = await CallAsync(new { op = "still", index = practicing ? practiceIndex : Index });
            if (revision != stillRevision) return;
            photo = Bitmap(data);
            still.Source = photo;
        }
        Paint();
    }

    private Rect Area
    {
        get
        {
            double width = photo?.PixelWidth ?? 16, height = photo?.PixelHeight ?? 9;
            double scale = Math.Min(stage.ActualWidth / width, stage.ActualHeight / height);
            return new Rect((stage.ActualWidth - width * scale) / 2, (stage.ActualHeight - height * scale) / 2, width * scale, height * scale);
        }
    }

    private void Put(FrameworkElement element, double left, double top)
    {
        Canvas.SetLeft(element, left);
        Canvas.SetTop(element, top);
        overlay.Children.Add(element);
    }

    private void Paint()
    {
        overlay.Children.Clear();
        var area = Area;
        if (area.Width <= 0 || area.Height <= 0) return;
        stage.Clip = new RectangleGeometry { Rect = new Rect(0, 0, stage.ActualWidth, stage.ActualHeight) };
        var accent = new SolidColorBrush(Colors.Aquamarine);
        if (photo == null)
        {
            Put(new Rectangle { Width = area.Width, Height = area.Height, Fill = new SolidColorBrush(Colors.MidnightBlue),
                Stroke = new SolidColorBrush(Colors.SlateGray), StrokeThickness = 2 }, area.X, area.Y);
            for (int i = 1; i < 10; i++)
            {
                var brush = new SolidColorBrush(Windows.UI.Color.FromArgb(60, 135, 180, 210));
                Put(new Rectangle { Width = 1, Height = area.Height, Fill = brush }, area.X + area.Width * i / 10, area.Y);
                Put(new Rectangle { Width = area.Width, Height = 1, Fill = brush }, area.X, area.Y + area.Height * i / 10);
            }
        }
        if (page == 1 && !practicing) return;
        var step = VisibleStep;
        double fx = practicing && step != null ? step.At.X / 1e6 : x.Value / 100;
        double fy = practicing && step != null ? step.At.Y / 1e6 : y.Value / 100;
        if (!double.IsFinite(fx) || !double.IsFinite(fy)) return;
        if (step?.Control is Metadata control)
        {
            Put(new Rectangle
            {
                Width = area.Width * (control.Max.X - control.Min.X) / 1e6,
                Height = area.Height * (control.Max.Y - control.Min.Y) / 1e6,
                Stroke = accent, StrokeThickness = 2, Fill = new SolidColorBrush(Windows.UI.Color.FromArgb(36, 45, 242, 170))
            }, area.X + area.Width * control.Min.X / 1e6, area.Y + area.Height * control.Min.Y / 1e6);
        }
        double cx = area.X + fx * area.Width, cy = area.Y + fy * area.Height;
        Put(new Ellipse { Width = 34, Height = 34, Stroke = new SolidColorBrush(Colors.MidnightBlue), StrokeThickness = 7 }, cx - 17, cy - 17);
        Put(new Ellipse { Width = 30, Height = 30, Stroke = accent, StrokeThickness = 3 }, cx - 15, cy - 15);
        Put(new Ellipse { Width = 6, Height = 6, Fill = accent }, cx - 3, cy - 3);
    }

    private void Position(Point p)
    {
        var area = Area;
        if (area.Width < 1 || area.Height < 1) return;
        x.Value = Math.Round(100 * Math.Clamp((p.X - area.X) / area.Width, 0, 1), 4);
        y.Value = Math.Round(100 * Math.Clamp((p.Y - area.Y) / area.Height, 0, 1), 4);
    }

    private int[] Local(Point p) => [(int)Math.Floor(p.X - Area.X), (int)Math.Floor(p.Y - Area.Y)];

    private void Press(object sender, PointerRoutedEventArgs e)
    {
        var p = e.GetCurrentPoint(stage);
        if (pointer != null || busy || exporting || !p.Properties.IsLeftButtonPressed || !Area.Contains(p.Position)) return;
        if (page == 1 && !practicing) return;
        if (!practicing && Selected?.Control != null) { Notify("Use point only to move the marker."); return; }
        if (!stage.CapturePointer(e.Pointer)) return;
        pointer = e.Pointer.PointerId;
        pressed = Environment.TickCount64;
        down = Local(p.Position);
        if (!practicing) Position(p.Position);
    }

    private void Drag(object sender, PointerRoutedEventArgs e)
    {
        if (pointer == e.Pointer.PointerId && !practicing) Position(e.GetCurrentPoint(stage).Position);
    }

    private async void Release(object sender, PointerRoutedEventArgs e)
    {
        if (pointer != e.Pointer.PointerId) return;
        pointer = null;
        stage.ReleasePointerCapture(e.Pointer);
        var p = e.GetCurrentPoint(stage).Position;
        if (!practicing) { Position(p); return; }
        if (down == null) return;
        int index = practiceIndex;
        await GuardAsync(async () =>
        {
            var data = await CallAsync(new
            {
                op = "rehearse", index, width = (int)Math.Ceiling(Area.Width), height = (int)Math.Ceiling(Area.Height),
                down, up = Local(p), ms = Environment.TickCount64 - pressed
            });
            if (!practicing || index != practiceIndex) return;
            if (data.GetProperty("hit").GetBoolean()) await Advance(false);
            else instructions.Text = "Try again. Click and release on the target without dragging.";
        });
    }

    private async Task StartPractice()
    {
        RequireApplied();
        if (Selected == null || exporting) throw new InvalidOperationException("Open a guide or add steps first.");
        if (!await ConfirmAsync("Start an in-window rehearsal?", "Follow markers inside Ghost using your own clicks. This does not run or inspect another app.", "Start")) return;
        practicing = skip.IsEnabled = stop.IsEnabled = true;
        practiceIndex = skipped = 0;
        await PracticeStep();
    }

    private async Task PracticeStep()
    {
        if (VisibleStep is not Step s || draft == null) return;
        rehearsalText.Text = $"{practiceIndex + 1} of {draft.Steps.Length}   ·   {s.App}   ·   {s.Caption}";
        instructions.Text = $"Click the highlighted target.   •   {skipped} skipped";
        await ShowImage();
    }

    private async Task Advance(bool omit)
    {
        if (!practicing || draft == null) return;
        if (omit) skipped++;
        if (++practiceIndex >= draft.Steps.Length)
            await StopPractice($"Finished: {draft.Steps.Length - skipped} completed, {skipped} skipped.");
        else await PracticeStep();
    }

    private async Task StopPractice(string message)
    {
        practicing = skip.IsEnabled = stop.IsEnabled = false;
        rehearsalText.Text = message;
        instructions.Text = "Start again to repeat this guide.";
        await ShowImage();
    }

    private FrameworkElement Studio()
    {
        movieName.Text = "Walkthrough";
        AutomationProperties.SetName(scrub, "Movie playhead");
        scrub.ValueChanged += async (_, _) =>
        {
            if (filling) return;
            StopMovie();
            previewFrom = null;
            UpdatePlayhead();
            await GuardAsync(RenderPlayhead);
        };
        captions.Click += async (_, _) => await GuardAsync(RenderFrame);
        cancel.Click += (_, _) => { cancelling = true; cancel.IsEnabled = false; };
        previewMovie.Click += async (_, _) => await GuardAsync(() => PlayMovie(false));
        var left = Pane(new StackPanel { Spacing = 10, Children = { clipPicker, timeline } },
            new Border { Background = new SolidColorBrush(Colors.MidnightBlue), Child = frame, CornerRadius = new(10) },
            new StackPanel { Spacing = 8, Children = { scrub,
                new ScrollViewer
                {
                    HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
                    VerticalScrollMode = ScrollMode.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
                    Content = Strip(previewMovie, ActionButton("From start", () => PlayMovie(true)), ActionButton("Step start", StepStart),
                        ActionButton("Show click", ShowClick))
                },
                progress, movieStatus, cancel } });
        var right = new StackPanel
        {
            Spacing = 10, Children =
            {
                Heading("Still & timing"), Strip(ActionButton("Add images…", Attach), ActionButton("Use previous", () => StepCommand("reuse"))),
                Strip(ActionButton("Remove", () => StepCommand("detach")), ActionButton("Fill gaps", () => StepCommand("fill"))),
                Note("Batch adds fill consecutive empty steps, sorted by filename. Use PNG or JPEG client areas."),
                TimingControl(move), TimingControl(pause), zoom, captions, Strip(ActionButton("Apply timing", async () =>
                {
                    RequireApplied(applyingTiming: true);
                    await Change(new { op = "timing", index = Index, timing = new { move_ds = Scaled(move, 10), pause_ds = Scaled(pause, 10), zoom = (int)zoom.Value } });
                }), ActionButton("Revert", () => { ResetTiming(); return Task.CompletedTask; })),
                ActionButton("Default timing & zoom", () =>
                {
                    RequireApplied(applyingTiming: true);
                    return Change(new { op = "timing", index = Index, timing = new { move_ds = 12, pause_ds = 18, zoom = 180 } });
                }),
                Heading("Silent video"), format, movieName, ActionButton("Export to folder", Export, true),
                Note("1280 × 720 at 30 fps. Images are not redacted. Use reviewed stills only. Never overwrites an existing video.")
            }
        };
        return Split(left, right);
    }

    private async Task RenderFrame()
    {
        frameRevision++;
        if (rendering || exporting || page != 2 || draft == null) return;
        rendering = true;
        try
        {
            while (page == 2 && !exporting && draft != null)
            {
                var (index, local) = Playhead();
                if (index < 0 || draft.Steps[index].Clip.Image == null) { frame.Source = null; break; }
                int revision = frameRevision;
                var data = await CallAsync(new { op = "preview", index, frame = local, captions = captions.IsChecked == true });
                if (revision != frameRevision) continue;
                frame.Source = Bitmap(data);
                break;
            }
        }
        finally { rendering = false; }
    }

    private async Task Export()
    {
        RequireApplied();
        StopMovie();
        if (draft is not { Steps.Length: > 0 } || draft.Steps.Any(s => s.Clip.Image == null))
            throw new InvalidOperationException("Attach a reviewed image to every step.");
        bool notes = captions.IsChecked == true;
        if (!await ConfirmAsync($"Export {draft.Steps.Length} steps ({TotalFrames / 30.0:0.0} s)?",
            (format.SelectedIndex == 0 ? "MP4 uses Windows H.264. If unavailable, try AVI. " : "Motion JPEG AVI can be large and is limited to 2 GiB. ") +
            "This writes the full images without redaction. " +
            (notes ? "Your typed prompts are included." : "Only generic prompts are included."), "Choose folder")) return;
        if (await OpenFolderAsync() is not string folder) return;
        var kind = format.SelectedIndex == 0 ? "mp4" : "avi";
        string name = movieName.Text.Trim();
        await VideoJob(new { op = "export", folder, name, format = kind, captions = notes, confirmed = true }, $"Saved {name}.{kind}.", false);
    }
}
