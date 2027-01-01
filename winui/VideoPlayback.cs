using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly Button previewMovie = new() { Content = "Preview" };
    private int previewGeneration;
    private int? previewFrom;
    private bool previewing;
    private int TotalFrames => draft?.Steps.Sum(step => step.Clip.Frames) ?? 0;
    private int StartFrame(int step) => draft?.Steps.Take(step).Sum(s => s.Clip.Frames) ?? 0;

    private static Grid TimingControl(NumberBox value)
    {
        var slider = new Slider
        {
            Minimum = value.Minimum, Maximum = value.Maximum, Value = value.Value, StepFrequency = 0.1,
            VerticalAlignment = VerticalAlignment.Bottom
        };
        AutomationProperties.SetName(slider, $"{value.Header}");
        slider.ValueChanged += (_, e) => { if (value.IsEnabled) value.Value = Math.Round(e.NewValue, 1); };
        value.ValueChanged += (_, e) => { if (double.IsFinite(e.NewValue)) slider.Value = e.NewValue; };
        value.IsEnabledChanged += (_, _) => slider.IsEnabled = value.IsEnabled;
        return RustyUi.Cells((value, 1), (slider, 1.45));
    }

    private (int Index, int Offset) Playhead()
    {
        if (draft == null) return (-1, 0);
        int local = (int)scrub.Value;
        for (int i = 0; i < draft.Steps.Length; i++)
        {
            int frames = draft.Steps[i].Clip.Frames;
            if (local < frames) return (i, local);
            local -= frames;
        }
        return (-1, 0);
    }

    private void UpdatePlayhead()
    {
        int index = Playhead().Index;
        playTime.Text = index < 0 ? "" : $"{scrub.Value / 30:0.0} / {TotalFrames / 30.0:0.0} s";
        missingStill.Visibility = ShowIf(index < 0 || draft == null || draft.Steps[index].Clip.Image == null);
        timeline.Text = index < 0 || draft == null ? "Open a walkthrough or add a step first." :
            $"Step {index + 1} of {draft.Steps.Length}    •    " +
            $"X {draft.Steps[index].At.X / 10000.0:0.#}%  Y {draft.Steps[index].At.Y / 10000.0:0.#}%    •    {draft.Steps[index].Clip.Image ?? "Needs an image"}";
    }

    private void StopMovie()
    {
        previewGeneration++;
        previewing = false;
        previewMovie.Content = "Preview";
    }

    private async Task SeekMovie(int position)
    {
        filling = true;
        try { scrub.Value = Math.Clamp(position, 0, Math.Max(0, TotalFrames - 1)); }
        finally { filling = false; }
        UpdatePlayhead();
        await RenderPlayhead();
    }

    private async Task RenderPlayhead()
    {
        if (busy) return;
        while (page == 2 && !exporting && !FieldChanges() && !TimingChanges())
        {
            int index = Playhead().Index;
            if (index < 0 || index == Index) break;
            await Change(new { op = "select", index }, keepPlayhead: true);
        }
        await RenderFrame();
    }

    private Task StepStart()
    {
        RequireApplied();
        if (Selected == null) throw new InvalidOperationException("Add a step first.");
        StopMovie();
        previewFrom = null;
        return SeekMovie(StartFrame(Index));
    }

    private async Task ShowClick()
    {
        RequireApplied();
        if (Selected?.Clip.Image == null) throw new InvalidOperationException("Attach an image to this step first.");
        StopMovie();
        previewFrom = StartFrame(Index);
        await SeekMovie(StartFrame(Index) + Selected.Clip.Timing.Move * 3);
    }

    private async Task PlayMovie(bool restart)
    {
        if (previewing)
        {
            StopMovie();
            if (!restart) return;
        }
        RequireApplied();
        if (draft == null || Selected == null) throw new InvalidOperationException("Open a guide or add steps first.");
        int start = restart || scrub.Value >= TotalFrames - 1 ? 0 : previewFrom ?? (int)scrub.Value;
        previewFrom = null;
        int generation = ++previewGeneration;
        previewing = true;
        previewMovie.Content = "Pause";
        movieStatus.Text = "Previewing in Ghost. No desktop observation.";
        var clock = Stopwatch.StartNew();
        int boundary = 0;
        int next = 0;
        try
        {
            while (generation == previewGeneration && page == 2 && !exporting)
            {
                int requested = Math.Min(TotalFrames - 1, start + (int)(clock.Elapsed.TotalSeconds * 30));
                while (boundary <= requested && next < draft.Steps.Length)
                {
                    var clip = draft.Steps[next].Clip;
                    if (boundary + clip.Frames > start && clip.Image == null)
                    {
                        movieStatus.Text = $"Attach a still for step {next + 1} to continue.";
                        await SeekMovie(Math.Max(start, boundary));
                        return;
                    }
                    next++;
                    boundary += clip.Frames;
                }
                await SeekMovie(requested);
                if (requested >= TotalFrames - 1) break;
                await Task.Delay(32);
            }
        }
        finally
        {
            if (generation == previewGeneration) StopMovie();
            if (movieStatus.Text.StartsWith("Previewing", StringComparison.Ordinal)) movieStatus.Text = "";
        }
    }

    private async Task VideoJob(object request, string success, bool importing)
    {
        exporting = cancel.IsEnabled = true;
        cancelling = false;
        frameRevision++;
        EnableEditing(false);
        cancel.Content = importing ? "Cancel import" : "Cancel export";
        cancel.Visibility = progress.Visibility = Visibility.Visible;
        movieStatus.Text = importing ? "Validating images…" : "Preparing export…";
        progress.Value = 0;
        try
        {
            await CallAsync(request);
            while (true)
            {
                await Task.Delay(120);
                var state = await CallAsync(new { op = cancelling ? "cancel" : "progress" });
                int total = state.GetProperty("total").GetInt32(), done = state.GetProperty("done").GetInt32();
                progress.Value = done / (double)Math.Max(1, total);
                movieStatus.Text = $"{(importing ? "Loading image" : "Encoding frame")} {done} of {total}…";
                if (state.GetProperty("running").GetBoolean()) continue;
                if (state.TryGetProperty("cancelled", out var flag) && flag.GetBoolean())
                {
                    movieStatus.Text = importing ? "Import cancelled. Original stills retained." : "Export cancelled.";
                    return;
                }
                break;
            }
            movieStatus.Text = success;
        }
        catch
        {
            movieStatus.Text = importing ? "Images could not be added. Review the selection and try again." : "Export did not finish.";
            throw;
        }
        finally
        {
            exporting = cancel.IsEnabled = false;
            cancel.Visibility = progress.Visibility = Visibility.Collapsed;
            EnableEditing(true);
        }
        if (importing) await Change(new { op = "state" });
    }
}
