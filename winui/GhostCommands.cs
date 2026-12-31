using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.Storage.Pickers;
using Windows.System;
using Windows.UI.Core;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private void WireCommands()
    {
        Root.PreviewKeyDown += GhostKeys;
        Root.AllowDrop = true;
        Root.DragOver += (_, e) =>
        {
            if (!desktopActive && !exporting && e.DataView.Contains(StandardDataFormats.StorageItems))
                e.AcceptedOperation = DataPackageOperation.Copy;
        };
        Root.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            var deferral = e.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await e.DataView.GetStorageItemsAsync();
                    if (items.Any(i => i is not StorageFile))
                        throw new InvalidOperationException("Drop one .ghost file or reviewed PNG/JPEG stills, not folders.");
                    await ReviewGhost(items.Select(i => i.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };
        var menu = new MenuFlyout();
        void Add(string title, Func<Task> execute)
        {
            var item = new MenuFlyoutItem { Text = title };
            item.Click += async (_, _) => await GuardAsync(execute);
            menu.Items.Add(item);
        }
        Add("Re-record target…", () => DesktopSession("replace"));
        Add("Duplicate", () => StepCommand("duplicate"));
        Add("Move earlier", () => MoveBy(-1));
        Add("Move later", () => MoveBy(1));
        Add("Delete…", Delete);
        stepPicker.ContextFlyout = menu;
        editor.ContextFlyout = menu;
    }

    private void EnableEditing(bool enabled, bool keepScrub = false)
    {
        title.IsEnabled = app.IsEnabled = windowClass.IsEnabled = prompt.IsEnabled =
            move.IsEnabled = pause.IsEnabled = zoom.IsEnabled = captions.IsEnabled = enabled;
        scrub.IsEnabled = enabled || keepScrub;
        x.IsEnabled = y.IsEnabled = enabled && Selected?.Control == null;
    }

    private Task ResetFields() => Change(new { op = "state" }, keepTiming: TimingChanges());

    private async Task Attach()
    {
        RequireApplied();
        if (Selected == null) throw new InvalidOperationException("Add a step first.");
        StopMovie();
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        foreach (string extension in new[] { ".png", ".jpg", ".jpeg" }) picker.FileTypeFilter.Add(extension);
        var files = await picker.PickMultipleFilesAsync();
        if (files.Count > 0) await ReviewGhost(files.Select(i => i.Path).ToArray());
    }

    private async Task ReviewGhost(string[] paths)
    {
        if (busy || exporting || desktopActive || practicing || pointer != null)
            throw new InvalidOperationException("Finish the current operation before choosing files.");
        if (paths.Length == 1 && paths[0].EndsWith(".ghost", StringComparison.OrdinalIgnoreCase))
        {
            if (!await Discard()) return;
            await Change(new { op = "open", paths, discard = true });
            guidePath = paths[0];
            UpdateLocation();
            captions.IsChecked = false;
            GoTo(0);
            Notify("Opened for review. Nothing will play automatically.");
            return;
        }
        if (paths.Length is < 1 or > 500 || paths.Any(p =>
            System.IO.Path.GetExtension(p).ToLowerInvariant() is not (".png" or ".jpg" or ".jpeg")))
            throw new InvalidOperationException("Choose one .ghost guide or a set of PNG/JPEG stills. Do not mix file types.");
        RequireApplied();
        if (Selected is not { } step) throw new InvalidOperationException("Select a walkthrough step before adding images.");
        var summary = paths.Length == 1
            ? (step.Clip.Image == null ? $"Attach an image to step {Index + 1}?" : $"Replace the still for step {Index + 1}?")
            : $"Attach {paths.Length} images starting at step {Index + 1}?";
        if (!await ConfirmAsync(summary,
            "Use only reviewed client-area images. Multiple stills fill consecutive empty steps in filename order. Nothing is redacted or saved automatically.",
            "Add images")) return;
        StopMovie();
        if (page != 2) GoTo(2);
        await VideoJob(new { op = "attach", index = Index, paths }, $"Added {paths.Length} image(s). Review alignment with Show click.", true);
    }

    private static bool Held(VirtualKey key) =>
        (InputKeyboardSource.GetKeyStateForCurrentThread(key) & CoreVirtualKeyStates.Down) != 0;

    private async void GhostKeys(object sender, KeyRoutedEventArgs e)
    {
        if (hostDialog || hostClosing || hostCheckingClose || Held(VirtualKey.Menu)) return;
        if (e.Key == VirtualKey.Escape)
        {
            if (desktopActive) RequestStop();
            else if (exporting) { cancelling = true; cancel.IsEnabled = false; }
            else if (previewing) StopMovie();
            else if (practicing) await GuardAsync(() => StopPractice("Rehearsal stopped."));
            else return;
            e.Handled = true;
            return;
        }
        if (desktopActive || exporting || practicing || busy || pointer != null || Held(VirtualKey.Shift)) return;
        bool ctrl = Held(VirtualKey.Control);
        var focus = FocusManager.GetFocusedElement(Root.XamlRoot);
        if (focus is TextBox or NumberBox && e.Key is VirtualKey.Up or VirtualKey.Down or VirtualKey.Delete or VirtualKey.Space) return;
        Func<Task>? command = (ctrl, e.Key) switch
        {
            (true, VirtualKey.N) => New,
            (true, VirtualKey.O) => Open,
            (true, VirtualKey.S) => Save,
            (true, VirtualKey.R) when page != 2 => () => DesktopSession("append"),
            (true, VirtualKey.E) when page == 2 => Export,
            (true, VirtualKey.Up) => () => MoveBy(-1),
            (true, VirtualKey.Down) => () => MoveBy(1),
            (true, VirtualKey.D) => () => StepCommand("duplicate"),
            (true, VirtualKey.Delete) => Delete,
            (false, VirtualKey.F5) => () => page == 2 ? PlayMovie(true) : DesktopSession("play"),
            (false, VirtualKey.Space) when page == 2 && focus is not (ButtonBase or ComboBox) => () => PlayMovie(false),
            _ => null
        };
        if (command == null) return;
        e.Handled = true;
        if (!e.KeyStatus.WasKeyDown) await GuardAsync(command);
    }
}
