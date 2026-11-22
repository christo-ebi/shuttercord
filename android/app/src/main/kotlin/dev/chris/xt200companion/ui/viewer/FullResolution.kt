package dev.chris.xt200companion.ui.viewer

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapRegionDecoder
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.upright
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** Zoomed past this and held for [HOLD_MS], a photo fetches its original for full detail. */
private const val SHARP_FROM = 2f
private const val HOLD_MS = 400L
/** Let a pinch or pan come to rest before decoding tiles for it. */
private const val SETTLE_MS = 80L
/** Edge of a decoded tile, in bitmap pixels (about 1 MB each). */
private const val TILE = 512
/** Tiles must beat the preview by this much to be worth drawing. */
private const val SHARPER = 1.15f

/** The original JPEG, a region at a time. Sizes and rects are of the upright photo. */
internal class Original private constructor(private val decoder: BitmapRegionDecoder, private val orientation: Int) {
    private val storedW = decoder.width
    private val storedH = decoder.height
    val width = if (orientation >= 5) storedH else storedW
    val height = if (orientation >= 5) storedW else storedH

    /** [r] in the upright photo, as it sits in the stored (unturned) image. */
    private fun stored(r: Rect): Rect {
        val w = storedW
        val h = storedH
        return when (orientation) {
            2 -> Rect(w - r.right, r.top, w - r.left, r.bottom)
            3 -> Rect(w - r.right, h - r.bottom, w - r.left, h - r.top)
            4 -> Rect(r.left, h - r.bottom, r.right, h - r.top)
            5 -> Rect(r.top, r.left, r.bottom, r.right)
            6 -> Rect(r.top, h - r.right, r.bottom, h - r.left)
            7 -> Rect(w - r.bottom, h - r.right, w - r.top, h - r.left)
            8 -> Rect(w - r.bottom, r.left, w - r.top, r.right)
            else -> Rect(r)
        }
    }

    /** [r] at 1/[sample] size, turned upright. Null once closed or if it won't decode. */
    fun decode(r: Rect, sample: Int): Bitmap? = synchronized(this) {
        if (decoder.isRecycled) return null
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        val tile = runCatching { decoder.decodeRegion(stored(r), opts) }.getOrNull() ?: return null
        upright(tile, orientation)
    }

    fun close() = synchronized(this) { decoder.recycle() }

    companion object {
        fun open(bytes: ByteArray, orientation: Int): Original? =
            runCatching { BitmapRegionDecoder.newInstance(bytes, 0, bytes.size) }.getOrNull()
                ?.takeIf { it.width > 0 && it.height > 0 }
                ?.let { Original(it, orientation) }
    }
}

/** One tile of the upright photo: [TILE] × [sample] pixels square, at column [col], row [row]. */
internal data class Tile(val sample: Int, val col: Int, val row: Int) {
    fun rect(full: IntSize): Rect {
        val span = TILE * sample
        return Rect(col * span, row * span, minOf((col + 1) * span, full.width), minOf((row + 1) * span, full.height))
    }
}

/** What the zoom shows: enough to work out which tiles are on screen. */
private data class View(val scale: Float, val offset: Offset, val container: IntSize, val box: IntSize)

/**
 * Full-resolution detail of one photo while it is zoomed in: the original's visible
 * tiles, decoded at the sample size the screen needs.
 */
@Stable
class FullResolution {
    /** The photo's box before zooming, in pixels. */
    internal var box by mutableStateOf(IntSize.Zero)

    /** The original is on its way from the camera. */
    var loading by mutableStateOf(false)
        private set

    /** The upright original's size, while it is open. */
    internal var full by mutableStateOf(IntSize.Zero)
        private set
    internal val tiles = mutableStateMapOf<Tile, Bitmap>()

    /**
     * Wait for the zoom to rest at [SHARP_FROM] or more, fetch the original, then
     * keep the visible tiles decoded until cancelled (zoomed out, swiped away).
     */
    internal suspend fun run(cameras: CameraRepository, handle: Int, zoom: ZoomState, previewWidth: Int) {
        while (true) {
            snapshotFlow { zoom.scale >= SHARP_FROM }.first { it }
            val held = withTimeoutOrNull(HOLD_MS) { snapshotFlow { zoom.scale >= SHARP_FROM }.first { !it } } == null
            if (held) break
        }
        loading = true
        val original = try {
            val bytes = cameras.original(handle) ?: return
            val turn = cameras.orientation(handle)
            withContext(Dispatchers.Default) { Original.open(bytes, turn) } ?: return
        } finally {
            loading = false
        }
        try {
            full = IntSize(original.width, original.height)
            snapshotFlow { View(zoom.scale, zoom.offset, zoom.size, box) }.collectLatest { v ->
                delay(SETTLE_MS)
                update(original, v, previewWidth)
            }
        } finally {
            // Nothing decodes now: collectLatest waited for its last block to end.
            drop { true }
            full = IntSize.Zero
            original.close()
        }
    }

    /** Decode the tiles [v] shows, nearest the middle first, then let the rest go. */
    private suspend fun update(o: Original, v: View, previewWidth: Int) {
        val (scale, offset, container, box) = v
        if (box.width <= 0 || box.height <= 0 || container.width <= 0) return drop { true }
        // Photo pixels per box pixel.
        val kx = o.width / box.width.toFloat()
        val ky = o.height / box.height.toFloat()
        // Photo pixels per screen pixel decides the sample size.
        val ratio = kx / scale
        var sample = 1
        while (sample * 2 <= ratio) sample *= 2
        // Zoomed out far enough that the preview is as sharp.
        if (o.width / sample <= previewWidth * SHARPER) return drop { true }
        // The screen, in the box's own (unzoomed) pixels; zooming scales about the container's middle.
        val cx = container.width / 2f
        val cy = container.height / 2f
        val bx = (container.width - box.width) / 2f
        val by = (container.height - box.height) / 2f
        val left = ((cx + (-cx - offset.x) / scale - bx) * kx).coerceAtLeast(0f)
        val right = ((cx + (cx - offset.x) / scale - bx) * kx).coerceAtMost(o.width.toFloat())
        val top = ((cy + (-cy - offset.y) / scale - by) * ky).coerceAtLeast(0f)
        val bottom = ((cy + (cy - offset.y) / scale - by) * ky).coerceAtMost(o.height.toFloat())
        if (right <= left || bottom <= top) return drop { true }
        val visible = Rect(left.toInt(), top.toInt(), kotlin.math.ceil(right).toInt(), kotlin.math.ceil(bottom).toInt())
        val span = TILE * sample
        val midX = (left + right) / 2
        val midY = (top + bottom) / 2
        val wanted = buildList {
            for (row in top.toInt() / span..(bottom.toInt() - 1).coerceAtLeast(0) / span) {
                for (col in left.toInt() / span..(right.toInt() - 1).coerceAtLeast(0) / span) add(Tile(sample, col, row))
            }
        }.sortedBy { t ->
            val r = t.rect(full)
            val dx = r.exactCenterX() - midX
            val dy = r.exactCenterY() - midY
            dx * dx + dy * dy
        }
        // Off screen already: free them before decoding more.
        drop { it !in wanted && !Rect.intersects(it.rect(full), visible) }
        for (t in wanted) {
            if (t in tiles) continue
            val bitmap = withContext(Dispatchers.Default) { o.decode(t.rect(full), t.sample) } ?: continue
            tiles[t] = bitmap
        }
        // Coarser tiles still under the new ones.
        drop { it !in wanted }
    }

    private fun drop(which: (Tile) -> Boolean) {
        tiles.keys.filter(which).forEach { tiles.remove(it)?.recycle() }
    }
}

/**
 * Fetch the original and keep the visible part sharp while [zoom] is past 2×.
 * Only for JPEGs ([enabled]); stops when the photo is zoomed out or swiped away.
 */
@Composable
fun rememberFullResolution(
    cameras: CameraRepository,
    handle: Int,
    zoom: ZoomState,
    enabled: Boolean,
    previewWidth: Int,
): FullResolution {
    val state = remember(handle) { FullResolution() }
    LaunchedEffect(state, enabled, zoom.zoomed, previewWidth) {
        if (enabled && zoom.zoomed && previewWidth > 0) state.run(cameras, handle, zoom, previewWidth)
    }
    return state
}

/** The decoded tiles over the preview, filling the photo's box (inside the zoomed layer). */
@Composable
fun FullResolutionTiles(state: FullResolution, modifier: Modifier = Modifier) {
    val paint = remember { Paint(Paint.FILTER_BITMAP_FLAG) }
    val dst = remember { RectF() }
    Canvas(modifier.onSizeChanged { state.box = it }) {
        val full = state.full
        if (full.width <= 0 || full.height <= 0) return@Canvas
        val kx = size.width / full.width
        val ky = size.height / full.height
        drawIntoCanvas { canvas ->
            // Coarser ones first, so finer detail lands on top.
            for ((t, bitmap) in state.tiles.entries.sortedByDescending { it.key.sample }) {
                if (bitmap.isRecycled) continue
                val r = t.rect(full)
                dst.set(r.left * kx, r.top * ky, r.right * kx, r.bottom * ky)
                canvas.nativeCanvas.drawBitmap(bitmap, null, dst, paint)
            }
        }
    }
}
