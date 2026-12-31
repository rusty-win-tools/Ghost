using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ListView reviewSteps = new() { SelectionMode = ListViewSelectionMode.None };
    private readonly TextBlock reviewHeader = Note(""), desktopStatus = Note("Desktop observation is off.");
    private readonly Button stopDesktop = new() { Content = "Stop", IsEnabled = false };
    private readonly Button skipDesktop = new() { Content = "Skip", IsEnabled = false };
    private readonly Button usePoint = new() { Content = "Use saved point", IsEnabled = false };
    private readonly StackPanel desktopChoices = new() { Spacing = 10 };
    private bool desktopActive, desktopStopping;
    private int? desktopStep, requestedStep;
    private string desktopCommand = "poll";

    private FrameworkElement DesktopPage()
    {
        AutomationProperties.SetName(reviewSteps, "Review the walkthrough before playing");
        stopDesktop.Click += (_, _) => RequestStop();
        skipDesktop.Click += (_, _) => QueueDesktop("skip");
        usePoint.Click += async (_, _) => await GuardAsync(async () =>
        {
            int? step = desktopStep;
            if (step != null && await ConfirmAsync("Use the saved point for this step?",
                "The control could not be matched. Verify what is under the ring before clicking. The file is not changed.", "Use point")
                && step == desktopStep && usePoint.IsEnabled)
                QueueDesktop("use_point");
        });
        desktopChoices.Children.Add(ActionButton("Record clicks…", () => DesktopSession("append"), true));
        desktopChoices.Children.Add(ActionButton("Re-record selected target…", () => DesktopSession("replace")));
        desktopChoices.Children.Add(ActionButton("Start guided playback…", () => DesktopSession("play")));
        var side = new StackPanel
        {
            Spacing = 12, Children =
            {
                Heading("Desktop session"), desktopStatus, Strip(stopDesktop, skipDesktop), usePoint, desktopChoices,
                Note("Ctrl+Shift+F10 stops anywhere. Ctrl+Shift+F11 skips a playback step. Escape stops when Ghost has focus."),
                Note("Wait for the visible indicator before switching apps. You open the target window and click yourself. Ghost does not type, click or capture screenshots."),
                Note("Never follow a guide you don't trust. Window matching uses executable and class, not the document. Verify each target, especially point-only steps."),
                Note("For practice without desktop observation, use Rehearse. Images and movie timing are never part of a .ghost file.")
            }
        };
        return Split(Pane(reviewHeader, reviewSteps, Note("Check target names and notes for private information before sharing.")), side);
    }

    private void ShowReview()
    {
        reviewSteps.Items.Clear();
        if (draft == null) return;
        reviewHeader.Text = $"{draft.Title}   •   {draft.Steps.Length} steps";
        if (draft.Steps.Length == 0)
            reviewSteps.Items.Add(Note("Record a new walkthrough, add a target in Walkthrough or open a .ghost guide."));
        foreach (var (step, i) in draft.Steps.Select((s, i) => (s, i)))
        {
            var point = $"X {step.At.X / 10000.0:0.##}%   Y {step.At.Y / 10000.0:0.##}%";
            var details = step.Control is Metadata c
                ? $"{c.Kind}   •   ID {c.Id ?? "—"}   •   Label {c.Name ?? "—"}   •   {point}"
                : $"Point only   •   {point}";
            var edit = IconButton("\uE70F", $"Edit step {i + 1}");
            edit.Click += async (_, _) => await GuardAsync(async () =>
            {
                RequireApplied();
                await Change(new { op = "select", index = i });
                GoTo(0);
            });
            var text = new StackPanel
            {
                Spacing = 4, Children = { Label($"{i + 1:00}   {step.App}"), Note(step.Caption), Caption(step.Class), Note(details) }
            };
            reviewSteps.Items.Add(new ListViewItem
            {
                HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = Row(new Border(), text, edit)
            });
        }
    }

    private void RequestStop()
    {
        if (!desktopActive) return;
        desktopStopping = true;
        desktopCommand = "stop";
        stopDesktop.IsEnabled = skipDesktop.IsEnabled = usePoint.IsEnabled = false;
        desktopStatus.Text = "Stopping desktop guidance…";
    }

    private void QueueDesktop(string command)
    {
        if (!desktopActive || desktopStopping || desktopStep == null || desktopCommand != "poll") return;
        requestedStep = desktopStep;
        desktopCommand = command;
        skipDesktop.IsEnabled = usePoint.IsEnabled = false;
    }

    private async Task DesktopSession(string purpose)
    {
        RequireApplied();
        if (draft == null || hostDialog) return;
        bool play = purpose == "play", replace = purpose == "replace";
        if ((play || replace) && Selected == null) throw new InvalidOperationException("Add or open a step first.");
        if (!play && !replace && draft.Steps.Length >= 500) throw new InvalidOperationException("A guide holds up to 500 steps.");
        StopMovie();
        if (hostIndex != 3) GoTo(3);
        var across = new CheckBox { Content = "Record across foreground apps instead" };
        var labels = new CheckBox { Content = "Include short button and menu labels" };
        var scope = new StackPanel { Spacing = 12 };
        if (play)
        {
            scope.Children.Add(Note($"{draft.Title} • {draft.Steps.Length} steps. Switch to the correct window yourself using Alt+Tab."));
            scope.Children.Add(Note("Ghost will check the active window and observe left clicks while the indicator is visible. It never opens apps, types or clicks."));
            scope.Children.Add(Note("Only follow reviewed guides you trust. The ring may point at a different control if the layout has changed. Check before every click."));
        }
        else
        {
            scope.Children.Add(Note(replace
                ? $"The next eligible click replaces target {Index + 1}, keeping its prompt but clearing its image and movie timing. Stop before clicking to cancel."
                : "Wait for the indicator. Switch to the target with Alt+Tab. The first eligible left click selects the process and becomes the first new step. Further clicks append to this local draft."));
            if (!replace) scope.Children.Add(across);
            scope.Children.Add(Note("Ghost observes completed left clicks and stores the executable name, window class, relative positions and available control IDs and bounds."));
            scope.Children.Add(labels);
            scope.Children.Add(Note("No typing, field values, window titles or screenshots. IDs and labels may still reveal sensitive information. Avoid private screens."));
        }
        scope.Children.Add(Note(play ? "Ctrl+Shift+F10 stops anywhere. Ctrl+Shift+F11 skips a step." : "Ctrl+Shift+F10 stops recording anywhere."));
        var dialog = new ContentDialog
        {
            Title = play ? "Start guided playback?" : replace ? "Replace this target?" : "Record my clicks?",
            XamlRoot = Root.XamlRoot, Content = new ScrollViewer { Content = scope, MaxHeight = 365 },
            PrimaryButtonText = play ? "Start playback" : replace ? "Replace with next click" : "Start recording",
            CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        hostDialog = true;
        try { if (await dialog.ShowAsync() != ContentDialogResult.Primary) return; }
        finally { hostDialog = false; }

        desktopActive = true;
        desktopStopping = false;
        desktopCommand = "poll";
        desktopStep = requestedStep = null;
        desktopChoices.Visibility = Visibility.Collapsed;
        reviewSteps.IsEnabled = false;
        stopDesktop.IsEnabled = true;
        desktopStatus.Text = "Starting… Wait for the indicator.";
        try
        {
            var state = await CallAsync(new
            {
                op = "start_desktop",
                review = new
                {
                    purpose, confirmed = true, window = Hwnd.ToInt64(), owner = Environment.ProcessId,
                    labels = !play && labels.IsChecked == true, across = !play && !replace && across.IsChecked == true
                }
            });
            while (state.GetProperty("running").GetBoolean())
            {
                desktopStep = state.GetProperty("step").ValueKind == JsonValueKind.Number ? state.GetProperty("step").GetInt32() : null;
                if (!desktopStopping)
                {
                    desktopStatus.Text = state.GetProperty("message").GetString() ?? "";
                    skipDesktop.IsEnabled = play && desktopStep != null && desktopCommand == "poll";
                    usePoint.IsEnabled = skipDesktop.IsEnabled && state.GetProperty("allowPoint").GetBoolean();
                }
                await Task.Delay(120);
                string action = desktopCommand;
                int? step = requestedStep;
                desktopCommand = "poll";
                requestedStep = null;
                state = await CallAsync(new { op = "desktop", action, step });
            }
            desktopStatus.Text = $"{state.GetProperty("message")} Observation is off.";
        }
        catch
        {
            desktopStatus.Text = "Desktop session interrupted. Use Ctrl+Shift+F10 if the indicator is still visible.";
            throw;
        }
        finally
        {
            desktopActive = desktopStopping = stopDesktop.IsEnabled = skipDesktop.IsEnabled = usePoint.IsEnabled = false;
            desktopChoices.Visibility = Visibility.Visible;
            reviewSteps.IsEnabled = true;
            await GuardAsync(() => Change(new { op = "state" }));
        }
    }
}
