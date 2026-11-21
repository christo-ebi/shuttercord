package dev.chris.xt200companion.ui.viewer

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.launch

private const val MAX_SCALE = 5f
private const val DOUBLE_TAP_SCALE = 2.5f

/** Zoom and pan of one photo. Transform origin is the centre of the container. */
@Stable
class ZoomState {
    var scale by mutableFloatStateOf(1f)
        private set
    var offset by mutableStateOf(Offset.Zero)
        private set
    internal var size by mutableStateOf(IntSize.Zero)

    val zoomed: Boolean get() = scale > 1.01f

    private val center get() = Offset(size.width / 2f, size.height / 2f)

    /** Keep the zoomed content covering the container: no panning past an edge. */
    private fun clamp(o: Offset, s: Float): Offset {
        val maxX = size.width * (s - 1f) / 2f
        val maxY = size.height * (s - 1f) / 2f
        return Offset(o.x.coerceIn(-maxX, maxX), o.y.coerceIn(-maxY, maxY))
    }

    /** Scale by [zoom] around [focus] (screen point), then move by [pan]. */
    internal fun transform(zoom: Float, focus: Offset, pan: Offset) {
        val s = (scale * zoom).coerceIn(1f, MAX_SCALE)
        val q = focus - center
        // Keep the content under the focus point where it is.
        val o = q - (q - offset) * (s / scale) + pan
        scale = s
        offset = clamp(o, s)
    }

    internal fun set(s: Float, o: Offset) {
        scale = s
        offset = clamp(o, s)
    }

    fun reset() = set(1f, Offset.Zero)

    /** Where the offset would be when zooming from 1× to [s] centred on [focus]. */
    internal fun offsetFor(s: Float, focus: Offset): Offset = clamp(-(focus - center) * (s - 1f), s)
}

@Composable
fun rememberZoomState() = remember { ZoomState() }

/**
 * Pinch to zoom, double-tap to zoom in or back out, and one-finger pan while
 * zoomed. At 1× single-finger drags are left alone, so a pager around it still
 * swipes between photos.
 */
@Composable
fun Modifier.zoomable(state: ZoomState): Modifier {
    val scope = rememberCoroutineScope()
    val anim = remember { Animatable(0f) }
    return this
        .onSizeChanged { state.size = it }
        .pointerInput(state) {
            detectTapGestures(onDoubleTap = { tap ->
                val fromScale = state.scale
                val fromOffset = state.offset
                val toScale = if (state.zoomed) 1f else DOUBLE_TAP_SCALE
                val toOffset = if (state.zoomed) Offset.Zero else state.offsetFor(toScale, tap)
                scope.launch {
                    anim.snapTo(0f)
                    anim.animateTo(1f, spring(stiffness = 500f)) {
                        val t = value
                        state.set(
                            fromScale + (toScale - fromScale) * t,
                            fromOffset + (toOffset - fromOffset) * t,
                        )
                    }
                }
            })
        }
        .pointerInput(state) {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false)
                do {
                    val event = awaitPointerEvent()
                    val fingers = event.changes.count { it.pressed }
                    if (fingers > 1 || state.zoomed) {
                        val zoom = event.calculateZoom()
                        val pan = event.calculatePan()
                        val focus = event.calculateCentroid(useCurrent = true)
                        if (zoom != 1f || pan != Offset.Zero) {
                            state.transform(zoom, if (focus == Offset.Unspecified) Offset.Zero else focus, pan)
                        }
                        event.changes.forEach { if (it.positionChanged()) it.consume() }
                    }
                } while (event.changes.any { it.pressed })
            }
        }
        .graphicsLayer {
            scaleX = state.scale
            scaleY = state.scale
            translationX = state.offset.x
            translationY = state.offset.y
        }
}

/** Snap back to 1× when [active] turns false (e.g. the page was swiped away). */
@Composable
fun ResetWhenInactive(state: ZoomState, active: Boolean) {
    LaunchedEffect(active) { if (!active) state.reset() }
}
