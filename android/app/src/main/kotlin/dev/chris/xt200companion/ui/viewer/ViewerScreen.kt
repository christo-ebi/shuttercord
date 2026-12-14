package dev.chris.xt200companion.ui.viewer

import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.graphics.Color
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.activity.compose.BackHandler
import androidx.compose.material.icons.rounded.PlayArrow
import dev.chris.xt200companion.core.PhotoKind
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Fullscreen
import androidx.compose.material.icons.rounded.FullscreenExit
import androidx.compose.material.icons.rounded.LocationOn
import androidx.compose.material.icons.rounded.CameraRoll
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.core.PhotoInfo
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.PhotoDetails
import dev.chris.xt200companion.ui.components.PhotoBackdrop
import dev.chris.xt200companion.ui.components.sharedPhoto
import dev.chris.xt200companion.ui.components.clockText
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale

/**
 * One photo at a time on a blurred, colour-matched backdrop. Swipe between photos,
 * pinch or double-tap to zoom, tap the full-screen button (or zoom) to hide the
 * details.
 */
@Composable
fun ViewerScreen(
    cameras: CameraRepository,
    state: ConnectionState,
    start: Int,
    onDownload: (List<Int>) -> Unit,
    onBack: () -> Unit,
) {
    val count = (state as? ConnectionState.Connected)?.photoCount ?: 0
    val pager = rememberPagerState(initialPage = (start - 1).coerceAtLeast(0)) { count }
    val handle = pager.currentPage + 1
    val info by produceState<PhotoInfo?>(null, handle) { value = cameras.photo(handle) }
    // While a photo is zoomed, one-finger drags pan it instead of turning the page.
    var zoomed by remember { mutableStateOf(false) }
    var fullScreen by rememberSaveable { mutableStateOf(false) }
    // The movie playing (its handle, 0 for none) and how far it got, kept here so
    // turning the phone, which rebuilds the layout, carries on where it was.
    var playing by rememberSaveable { mutableStateOf(0) }
    var playedTo by rememberSaveable { mutableStateOf(0L) }
    val movie = MovieState(
        playing = playing,
        playedTo = playedTo,
        onPlay = { playing = it; playedTo = 0 },
        onProgress = { playedTo = it },
        onClose = { playing = 0 },
    )
    val immersive = fullScreen || zoomed
    // Back leaves full screen first, as in other photo viewers.
    BackHandler(enabled = fullScreen) { fullScreen = false }
    val backdrop by produceState(cameras.cachedThumbnail(handle), handle) {
        value = cameras.cachedThumbnail(handle) ?: cameras.thumbnail(handle)
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        // Landscape: the details stand beside the photo, which keeps the full height.
        val wide = maxWidth > maxHeight
        Crossfade(backdrop, label = "backdrop") { PhotoBackdrop(it, Modifier.fillMaxSize(), blur = 48.dp, alpha = 0.75f) }
        val pad by animateDpAsState(if (immersive) 0.dp else 14.dp, label = "pad")
        val corner by animateDpAsState(if (immersive) 0.dp else 28.dp, label = "corner")
        val photos = @Composable { modifier: Modifier ->
            Column(modifier) {
                Row(
                    Modifier.statusBarsPadding().padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilledTonalIconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, "Back") }
                    Spacer(Modifier.weight(1f))
                    FilledTonalIconButton(onClick = { fullScreen = !fullScreen }) {
                        Icon(if (fullScreen) Icons.Rounded.FullscreenExit else Icons.Rounded.Fullscreen, "Full screen")
                    }
                }
                HorizontalPager(
                    pager,
                    beyondViewportPageCount = 1,
                    userScrollEnabled = !zoomed,
                    pageSpacing = 12.dp,
                    modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = pad),
                ) { page ->
                    val current = page == pager.currentPage
                    Page(cameras, page + 1, current, shared = page + 1 == start, corner = corner, movie = movie, onZoomed = { if (current) zoomed = it })
                }
                Dots(pager.currentPage, count)
                if (!wide) {
                    AnimatedVisibility(!immersive, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
                        Details(cameras, handle, info, onDownload)
                    }
                }
                Spacer(Modifier.navigationBarsPadding().height(8.dp))
            }
        }
        if (wide) {
            Row(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))) {
                photos(Modifier.weight(1f).fillMaxHeight())
                AnimatedVisibility(!immersive, enter = expandHorizontally() + fadeIn(), exit = shrinkHorizontally() + fadeOut()) {
                    Box(
                        Modifier
                            .width(380.dp)
                            .fillMaxHeight()
                            .verticalScroll(rememberScrollState())
                            .statusBarsPadding()
                            .navigationBarsPadding()
                            .padding(top = 64.dp, bottom = 16.dp),
                    ) { Details(cameras, handle, info, onDownload) }
                }
            }
        } else {
            photos(Modifier.fillMaxSize())
        }
    }
}

@Composable
private fun Page(
    cameras: CameraRepository,
    handle: Int,
    current: Boolean,
    shared: Boolean,
    corner: androidx.compose.ui.unit.Dp,
    movie: MovieState,
    onZoomed: (Boolean) -> Unit,
) {
    val zoom = rememberZoomState()
    ResetWhenInactive(zoom, current)
    LaunchedEffect(zoom.zoomed, current) { if (current) onZoomed(zoom.zoomed) }
    // The cached thumbnail shows at once; the phone-sized copy replaces it when it arrives.
    val preview by produceState<ImageBitmap?>(null, handle) { value = cameras.preview(handle) }
    val shown = preview ?: cameras.cachedThumbnail(handle)
    val kind by produceState<PhotoKind?>(null, handle) { value = cameras.photo(handle)?.kind }
    // Zoomed in on a JPEG, the original fills in the detail the preview lacks.
    val sharp = rememberFullResolution(cameras, handle, zoom, enabled = current && kind == PhotoKind.JPEG, previewWidth = preview?.width ?: 0)
    Box(
        Modifier
            .fillMaxSize()
            .then(if (shared) Modifier.sharedPhoto(handle, corner = 28.dp) else Modifier)
            .clipToBounds(),
        contentAlignment = Alignment.Center,
    ) {
        // Movies don't zoom: the thumbnail is all there is to see until one plays.
        val zoomIf = if (kind == PhotoKind.MOVIE) Modifier else Modifier.zoomable(zoom)
        Crossfade(shown, label = "photo", modifier = Modifier.fillMaxSize().then(zoomIf).testTag("photo-$handle")) { image ->
            if (image != null) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Box(
                        Modifier
                            .aspectRatio(image.width.toFloat() / image.height.coerceAtLeast(1))
                            .clip(RoundedCornerShape(corner)),
                    ) {
                        Image(
                            image,
                            contentDescription = "Photo $handle",
                            contentScale = ContentScale.Fit,
                            modifier = Modifier.fillMaxSize(),
                        )
                        if (image === preview) FullResolutionTiles(sharp, Modifier.matchParentSize())
                    }
                }
            }
        }
        if (preview == null) LoadingIndicator()
        if (kind == PhotoKind.MOVIE) Movie(cameras, handle, current, corner, movie)
        AnimatedVisibility(
            sharp.loading,
            enter = fadeIn(),
            exit = fadeOut(),
            modifier = Modifier.align(Alignment.BottomCenter).padding(16.dp),
        ) { FullResolutionBadge() }
    }
}

/** While the original downloads for a zoomed-in photo. */
@Composable
private fun FullResolutionBadge() {
    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.scrim.copy(alpha = 0.6f), contentColor = Color.White) {
        Row(Modifier.padding(start = 8.dp, end = 14.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            LoadingIndicator(Modifier.size(28.dp), color = Color.White)
            Spacer(Modifier.width(6.dp))
            Text("Loading full resolution", style = MaterialTheme.typography.labelMedium)
        }
    }
}

/**
 * A movie shows its thumbnail. Once saved on the phone it plays here, from the
 * phone's copy; until then the badge says how. Leaving the page stops it.
 */
@Composable
private fun Movie(cameras: CameraRepository, handle: Int, current: Boolean, corner: androidx.compose.ui.unit.Dp, movie: MovieState) {
    val saved = rememberSavedCopy(cameras, handle)
    val length by produceState<Long?>(null, handle) { value = cameras.movieLength(handle) }
    val playing = movie.playing == handle
    LaunchedEffect(current) { if (!current && playing) movie.onClose() }
    val copy = saved
    when {
        copy != null && playing -> MoviePlayer(copy, corner, startAt = movie.playedTo, onProgress = movie.onProgress, onClose = movie.onClose)
        copy != null -> Button(
            onClick = { movie.onPlay(handle) },
            colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.scrim.copy(alpha = 0.6f), contentColor = Color.White),
            modifier = Modifier.height(ButtonDefaults.MediumContainerHeight).testTag("play-movie"),
        ) {
            Icon(Icons.Rounded.PlayArrow, contentDescription = null)
            Spacer(Modifier.width(8.dp))
            Text(length?.let { "Play · ${clockText(it)}" } ?: "Play", style = MaterialTheme.typography.titleMedium)
        }
        else -> Surface(shape = CircleShape, color = MaterialTheme.colorScheme.scrim.copy(alpha = 0.6f), contentColor = Color.White) {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.PlayArrow, null)
                Spacer(Modifier.width(8.dp))
                Text(
                    (length?.let { "Video · ${clockText(it)}" } ?: "Video") + " · save it to the phone to play",
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
    }
}

/** Which movie plays in the viewer, and how far it got. */
private class MovieState(
    val playing: Int,
    val playedTo: Long,
    val onPlay: (Int) -> Unit,
    val onProgress: (Long) -> Unit,
    val onClose: () -> Unit,
)

/** Where you are in the card: the current dot stretches into a pill. */
@Composable
private fun Dots(current: Int, count: Int) {
    if (count < 2) return
    val window = 7
    val first = (current - window / 2).coerceIn(0, (count - window).coerceAtLeast(0))
    Row(
        Modifier.fillMaxWidth().padding(vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
    ) {
        for (i in first until minOf(count, first + window)) {
            val on = i == current
            val w by animateDpAsState(if (on) 20.dp else 6.dp, label = "dot")
            val a by animateFloatAsState(if (on) 1f else 0.45f, label = "dot-alpha")
            Box(
                Modifier.size(w, 6.dp).clip(CircleShape).background(
                    if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = a),
                ),
            )
        }
    }
}

@Composable
private fun Details(cameras: CameraRepository, handle: Int, info: PhotoInfo?, onDownload: (List<Int>) -> Unit) {
    // EXIF arrives with the preview, the maker notes maybe a moment later (from
    // the original); look again until they're in, for a few seconds.
    val details by produceState<PhotoDetails?>(cameras.details(handle), handle) {
        repeat(40) {
            cameras.details(handle)?.let { value = it; if (it.complete) return@produceState }
            kotlinx.coroutines.delay(250)
        }
    }
    Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column {
            Text(info?.name ?: " ", style = MaterialTheme.typography.headlineSmallEmphasized, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val length by produceState<Long?>(null, handle) { value = cameras.movieLength(handle) }
            Text(
                info?.let { summary(it, upright = cameras.isPortrait(handle), length = length) } ?: " ",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        // Once saved, the phone's copy can be shared or deleted instead.
        val copy = rememberSavedCopy(cameras, handle)
        if (copy != null && info != null) {
            PhoneCopyActions(cameras, info.name, copy)
        } else {
            Button(
                onClick = { onDownload(listOf(handle)) },
                modifier = Modifier.fillMaxWidth().height(ButtonDefaults.MediumContainerHeight),
            ) {
                Icon(Icons.Rounded.Download, contentDescription = "Download to phone")
                Spacer(Modifier.width(8.dp))
                Text("Save to phone", style = MaterialTheme.typography.titleMedium)
            }
        }
        val d = details
        if (d != null) {
            Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainer.copy(alpha = 0.92f)) {
                Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("SHOT WITH", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                    if (listOf(d.aperture, d.shutter, d.iso, d.focal).any { it != null }) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceAround) {
                            Stat(d.aperture, "Aperture")
                            Stat(d.shutter, "Shutter")
                            Stat(d.iso, "ISO")
                            Stat(d.focal, "Focal")
                        }
                    }
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        d.film?.let {
                            AssistChip(
                                onClick = {},
                                label = { Text(it, maxLines = 1) },
                                leadingIcon = { Icon(Icons.Rounded.CameraRoll, "Film simulation", Modifier.size(18.dp)) },
                                modifier = Modifier.testTag("film-simulation"),
                            )
                        }
                        d.lens?.let { AssistChip(onClick = {}, label = { Text(it, maxLines = 1) }) }
                        if (d.latitude != null && d.longitude != null) {
                            AssistChip(
                                onClick = {},
                                label = { Text(String.format(Locale.ROOT, "%.4f, %.4f", d.latitude, d.longitude)) },
                                leadingIcon = { Icon(Icons.Rounded.LocationOn, null, Modifier.size(18.dp)) },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Stat(value: String?, label: String) {
    if (value == null) return
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Text(value, style = MaterialTheme.typography.titleMedium)
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** "Sat 17 Oct 2026 · 09:00 · 6000 × 4000 · 11.2 MB", with a movie's length after the time. */
private fun summary(i: PhotoInfo, upright: Boolean, length: Long? = null): String = buildList {
    i.captured?.let { runCatching { LocalDateTime.parse(it).format(DateTimeFormatter.ofPattern("EEE d MMM yyyy · HH:mm")) }.getOrNull() }?.let(::add)
    length?.let { add(clockText(it)) }
    // Sizes as the camera stores them; a photo held upright is the other way round.
    if (i.width > 0u && i.height > 0u) add(if (upright) "${i.height} × ${i.width}" else "${i.width} × ${i.height}")
    add(if (i.size >= 1_000_000u) String.format(Locale.ROOT, "%.1f MB", i.size.toDouble() / 1_000_000) else "${(i.size.toLong() + 999) / 1000} kB")
}.joinToString(" · ")
