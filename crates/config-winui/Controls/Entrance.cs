using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;

namespace AvroKeyboardConfig.Controls;

/// First-entrance stagger for a page column: children fade in and rise 18 px,
/// 28 ms apart, via implicit show animations — they play when a child first
/// becomes visible, so cached pages do NOT replay on revisit. Nothing is
/// pre-hidden, so without composition the column simply renders unanimated.
public static class Entrance
{
    public static void Stagger(Panel container, int stepMs = 28, int maxChildren = 14)
    {
        int i = 0;
        foreach (var child in container.Children)
        {
            if (i >= maxChildren) break;
            var visual = ElementCompositionPreview.GetElementVisual(child);
            var comp = visual.Compositor;
            var group = comp.CreateAnimationGroup();

            var fade = comp.CreateScalarKeyFrameAnimation();
            fade.Target = "Opacity";
            fade.InsertKeyFrame(0.0f, 0.0f);
            fade.InsertExpressionKeyFrame(1.0f, "this.FinalValue");
            fade.Duration = TimeSpan.FromMilliseconds(220);

            var move = comp.CreateVector3KeyFrameAnimation();
            move.Target = "Offset";
            move.InsertExpressionKeyFrame(0.0f, "Vector3(this.FinalValue.X, this.FinalValue.Y + 18.0, 0.0)");
            move.InsertExpressionKeyFrame(1.0f, "this.FinalValue");
            move.Duration = TimeSpan.FromMilliseconds(260);

            fade.DelayBehavior = AnimationDelayBehavior.SetInitialValueBeforeDelay;
            fade.DelayTime = TimeSpan.FromMilliseconds(i * stepMs);
            move.DelayBehavior = AnimationDelayBehavior.SetInitialValueBeforeDelay;
            move.DelayTime = TimeSpan.FromMilliseconds(i * stepMs);
            group.Add(fade);
            group.Add(move);

            ElementCompositionPreview.SetImplicitShowAnimation(child, group);
            i++;
        }
    }
}
