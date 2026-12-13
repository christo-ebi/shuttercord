package dev.chris.xt200companion.ui.gallery

import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.LaunchedEffect
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FiberNew
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.RawOn
import androidx.compose.material.icons.rounded.SelectAll
import androidx.compose.material.icons.rounded.Usb
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.core.PhotoInfo
import dev.chris.xt200companion.core.PhotoKind
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.ImportHistory
import dev.chris.xt200companion.link.UsbCamera
import dev.chris.xt200companion.ui.NavBarClearance
import dev.chris.xt200companion.ui.components.sharedPhoto
import dev.chris.xt200companion.ui.components.clockText
import java.time.LocalDate
import java.time.format.DateTimeFormatter

private enum class Filter(val label: String) { All("All"), New("New"), Photos("Photos"), Raw("RAW"), Videos("Videos") }

private fun Filter.keeps(info: PhotoInfo?, imported: ImportHistory): Boolean = when (this) {
    Filter.All -> true
    Filter.New -> info != null && !imported.contains(info.name, info.size.toLong(), info.captured)
    Filter.Photos -> info?.kind == PhotoKind.JPEG
    Filter.Raw -> info?.kind == PhotoKind.RAW
    Filter.Videos -> info?.kind == PhotoKind.MOVIE
}

/** One day of photos, newest first. */
private class DayGroup(val day: String?, val handles: List<Int>)

/** Group handles 1..count (newest first) by capture day; files not yet described join the group above. */
private fun group(count: Int, catalog: Map<Int, PhotoInfo>, filter: Filter, imported: ImportHistory): List<DayGroup> {
    val groups = mutableListOf<Pair<String?, MutableList<Int>>>()
    for (h in 1..count) {
        val info = catalog[h]
        if (!filter.keeps(info, imported)) continue
        val day = info?.captured?.take(10)
        val last = groups.lastOrNull()
        if (last == null || day != null && day != last.first && last.first != null) {
            groups += day to mutableListOf(h)
        } else {
            if (last.first == null && day != null) groups[groups.lastIndex] = day to last.second
            groups.last().second += h
        }
    }
    return groups.map { DayGroup(it.first, it.second) }
}

private fun dayLabel(day: String?): String {
    val date = day?.let { runCatching { LocalDate.parse(it) }.getOrNull() } ?: return "On the card"
    val today = LocalDate.now()
    return when (date) {
        today -> "Today"
        today.minusDays(1) -> "Yesterday"
        else -> date.format(DateTimeFormatter.ofPattern(if (date.year == today.year) "EEE d MMM" else "d MMM yyyy"))
    }
}

@Composable
fun GalleryScreen(
    cameras: CameraRepository,
    state: ConnectionState,
    paired: Boolean,
    usb: UsbCamera,
    onConnect: () -> Unit,
    onConnectUsb: () -> Unit,
    onOpen: (Int) -> Unit,
    onDownload: (List<Int>) -> Unit,
    scrollToTop: Int = 0,
) {
    val simulated by cameras.simulated.collectAsStateWithLifecycle()
    AnimatedContent(
        targetState = state is ConnectionState.Connected,
        transitionSpec = { fadeIn(tween(300)) togetherWith fadeOut(tween(150)) },
        label = "gallery",
    ) { connected ->
        if (connected && state is ConnectionState.Connected) {
            Grid(cameras, state, onOpen, onDownload, scrollToTop)
        } else {
            NotConnected(paired, state, usb !is UsbCamera.None || simulated, onConnect, onConnectUsb)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Grid(
    cameras: CameraRepository,
    state: ConnectionState.Connected,
    onOpen: (Int) -> Unit,
    onDownload: (List<Int>) -> Unit,
    scrollToTop: Int,
) {
    val count = state.photoCount
    val gridState = rememberLazyGridState()
    // Gallery tapped again while showing: back to the newest photos.
    LaunchedEffect(scrollToTop) { if (scrollToTop > 0) gridState.animateScrollToItem(0) }
    val catalog by cameras.catalog.collectAsStateWithLifecycle()
    var filter by rememberSaveable { mutableStateOf(Filter.All) }
    val imported by cameras.imported.collectAsStateWithLifecycle()
    val newCount by cameras.newCount.collectAsStateWithLifecycle()
    val groups = remember(count, catalog, filter, imported) { group(count, catalog, filter, imported) }
    // Handles of the selected photos; empty = not selecting.
    var selected by rememberSaveable { mutableStateOf(listOf<Int>()) }
    // For lookups: a whole card can be selected.
    val selectedSet = remember(selected) { selected.toHashSet() }
    val selecting = selected.isNotEmpty()
    val haptics = LocalHapticFeedback.current
    fun toggle(handle: Int) {
        selected = if (handle in selectedSet) selected - handle else selected + handle
    }
    BackHandler(enabled = selecting) { selected = emptyList() }
    val kinds = remember(catalog) { catalog.values.map { it.kind }.toSet() }

    Box(Modifier.fillMaxSize()) {
        LazyVerticalGrid(
            columns = GridCells.Adaptive(108.dp),
            state = gridState,
            contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = NavBarClearance + 72.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
            // Below the status bar, so a pinned day header isn't hidden under it.
            modifier = Modifier.fillMaxSize().statusBarsPadding().testTag("gallery-grid"),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }, key = "header", contentType = "header") {
                Column(Modifier.padding(start = 8.dp, top = 16.dp, bottom = 4.dp)) {
                    Text("Gallery", style = MaterialTheme.typography.displaySmallEmphasized)
                    val videos = catalog.values.count { it.kind == PhotoKind.MOVIE }
                    Text(
                        buildString {
                            append(if (count == 1) "1 file" else "$count files")
                            if (videos > 0) append(if (videos == 1) " · 1 video" else " · $videos videos")
                            append(if (state.usb) " · USB" else " · Wi-Fi")
                            append(" · hold one to select")
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Row(
                        Modifier.padding(top = 14.dp).horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (f in Filter.entries) {
                            if (f == Filter.Raw && PhotoKind.RAW !in kinds) continue
                            if (f == Filter.Videos && PhotoKind.MOVIE !in kinds) continue
                            FilterChip(
                                selected = filter == f,
                                onClick = { filter = f },
                                label = { Text(if (f == Filter.New && newCount != null) "New · $newCount" else f.label) },
                                modifier = Modifier.testTag("filter-${f.name.lowercase()}"),
                                leadingIcon = {
                                    Icon(
                                        when (f) {
                                            Filter.All -> Icons.Rounded.PhotoLibrary
                                            Filter.New -> Icons.Rounded.FiberNew
                                            Filter.Photos -> Icons.Rounded.Image
                                            Filter.Raw -> Icons.Rounded.RawOn
                                            Filter.Videos -> Icons.Rounded.Movie
                                        },
                                        null,
                                        modifier = Modifier.size(FilterChipDefaults.IconSize),
                                    )
                                },
                                shape = CircleShape,
                            )
                        }
                    }
                }
            }
            if (groups.isEmpty() && filter == Filter.New && newCount == 0) {
                item(span = { GridItemSpan(maxLineSpan) }, key = "all-imported") {
                    Text(
                        "Everything on the card is already on this phone.",
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
            for (g in groups) {
                // The day being scrolled through stays pinned at the top; opaque, so photos pass under it.
                stickyHeader(key = "day-${g.day}-${g.handles.first()}", contentType = "day") {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .background(MaterialTheme.colorScheme.surface)
                            .padding(start = 8.dp, end = 8.dp, top = 14.dp, bottom = 6.dp),
                        verticalAlignment = Alignment.Bottom,
                    ) {
                        Text(dayLabel(g.day), style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                        Text("${g.handles.size}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                items(g.handles, key = { it }, contentType = { "photo" }) { handle ->
                    Thumbnail(
                        cameras,
                        handle,
                        info = catalog[handle],
                        selected = handle in selectedSet,
                        onClick = { if (selecting) toggle(handle) else onOpen(handle) },
                        onLongClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            toggle(handle)
                        },
                    )
                }
            }
        }

        // The selection's actions, rising from the bottom.
        AnimatedVisibility(
            selecting,
            enter = slideInVertically { it } + fadeIn(),
            exit = slideOutVertically { it } + fadeOut(),
            modifier = Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 100.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.primary,
                contentColor = MaterialTheme.colorScheme.onPrimary,
                shadowElevation = 8.dp,
                modifier = Modifier.padding(horizontal = 20.dp).fillMaxWidth().height(64.dp),
            ) {
                Row(Modifier.padding(start = 6.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { selected = emptyList() }) { Icon(Icons.Rounded.Close, "Clear selection") }
                    AnimatedContent(selected.size, label = "count", transitionSpec = {
                        (slideInVertically { if (targetState > initialState) it else -it } + fadeIn()) togetherWith
                            (slideOutVertically { if (targetState > initialState) -it else it } + fadeOut())
                    }) { n ->
                        Text("$n selected", style = MaterialTheme.typography.titleMedium)
                    }
                    Spacer(Modifier.weight(1f))
                    IconButton(onClick = { selected = groups.flatMap { it.handles } }) { Icon(Icons.Rounded.SelectAll, "Select all") }
                    Button(
                        onClick = {
                            // Oldest first, the order they were taken.
                            onDownload(selected.sortedDescending())
                            selected = emptyList()
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.onPrimary,
                            contentColor = MaterialTheme.colorScheme.primary,
                        ),
                        modifier = Modifier.testTag("download-selected"),
                    ) {
                        Icon(Icons.Rounded.Download, null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(if (selected.size == 1) "Save 1" else "Save ${selected.size}")
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Thumbnail(
    cameras: CameraRepository,
    handle: Int,
    info: PhotoInfo?,
    selected: Boolean,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val image by produceState<ImageBitmap?>(cameras.cachedThumbnail(handle), handle) {
        if (value == null) value = cameras.thumbnail(handle)
    }
    val shown by animateFloatAsState(if (image != null) 1f else 0f, tween(260), label = "thumb")
    // Selected photos sink into their cell and round off, like a pressed button.
    val inset by animateDpAsState(if (selected) 10.dp else 0.dp, spring(dampingRatio = 0.6f), label = "inset")
    val corner by animateDpAsState(if (selected) 22.dp else 10.dp, label = "corner")
    Box(
        Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(10.dp))
            .background(if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh)
            .combinedClickable(onClick = onClick, onLongClick = onLongClick)
            .semantics { this.selected = selected }
            .testTag("thumb-$handle"),
    ) {
        // The spring overshoots a little; padding must not go below zero.
        Box(Modifier.fillMaxSize().padding(inset.coerceAtLeast(0.dp)).clip(RoundedCornerShape(corner.coerceAtLeast(0.dp))).sharedPhoto(handle)) {
            image?.let {
                Image(
                    bitmap = it,
                    contentDescription = "Photo $handle",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize().graphicsLayer {
                        alpha = shown
                        scaleX = 0.96f + 0.04f * shown
                        scaleY = 0.96f + 0.04f * shown
                    },
                )
            }
        }
        // What the cell is, if not a JPEG: a play mark for videos, the file type for RAW.
        when (info?.kind) {
            PhotoKind.MOVIE -> {
                // Its length, read from the movie's header on the card.
                val length by produceState<Long?>(null, handle) { value = cameras.movieLength(handle) }
                Badge(Icons.Rounded.PlayArrow, length?.let(::clockText), Modifier.align(Alignment.BottomStart), description = "Video")
            }
            PhotoKind.RAW -> Badge(null, "RAF", Modifier.align(Alignment.BottomStart))
            else -> {}
        }
        AnimatedVisibility(
            selected,
            enter = scaleIn(spring(dampingRatio = 0.45f, stiffness = 600f)),
            exit = scaleOut(),
            modifier = Modifier.align(Alignment.TopStart).padding(4.dp),
        ) {
            Icon(
                Icons.Rounded.CheckCircle,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(24.dp).background(MaterialTheme.colorScheme.surface, CircleShape),
            )
        }
    }
}

@Composable
private fun Badge(icon: androidx.compose.ui.graphics.vector.ImageVector?, text: String?, modifier: Modifier, description: String? = null) {
    Row(
        modifier
            .padding(6.dp)
            .clip(CircleShape)
            .background(Color.Black.copy(alpha = 0.55f))
            .padding(horizontal = if (text == null) 3.dp else 6.dp, vertical = if (text == null) 3.dp else 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) Icon(icon, description, tint = Color.White, modifier = Modifier.size(16.dp))
        if (icon != null && text != null) Spacer(Modifier.width(2.dp))
        if (text != null) Text(text, style = MaterialTheme.typography.labelSmall, color = Color.White)
    }
}

/** Not connected: explain, and offer Wi-Fi or the cable. A shape turns slowly while waiting. */
@Composable
private fun NotConnected(paired: Boolean, state: ConnectionState, usbAvailable: Boolean, onConnect: () -> Unit, onConnectUsb: () -> Unit) {
    val spin = rememberInfiniteTransition(label = "spin")
    val angle by spin.animateFloat(0f, 360f, infiniteRepeatable(tween(14_000, easing = LinearEasing), RepeatMode.Restart), label = "angle")
    // Centred when it fits; in landscape it scrolls, clear of the floating bar.
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize().statusBarsPadding()) {
    Column(
        Modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .heightIn(min = maxHeight)
            .padding(start = 24.dp, end = 24.dp, top = 24.dp, bottom = NavBarClearance + 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            Modifier
                .size(132.dp)
                .graphicsLayer { rotationZ = angle }
                .clip(MaterialShapes.Cookie12Sided.toShape())
                .background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Icons.Rounded.PhotoLibrary,
                null,
                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                modifier = Modifier.size(52.dp).graphicsLayer { rotationZ = -angle },
            )
        }
        Spacer(Modifier.height(28.dp))
        Text(
            when {
                !paired -> "Pair your camera first"
                state is ConnectionState.Connecting -> "Connecting…"
                else -> "Connect to browse the card"
            },
            style = MaterialTheme.typography.headlineSmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            when {
                !paired -> "Go to Home and pair the camera; after that the gallery opens over Wi-Fi or USB."
                state is ConnectionState.Connecting -> state.step
                state is ConnectionState.Failed -> state.message
                else -> "Over the camera's Wi-Fi, or with a USB-C cable (USB MODE: USB CARD READER)."
            },
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (state !is ConnectionState.Connecting) {
            Spacer(Modifier.height(24.dp))
            if (paired) {
                Button(onClick = onConnect, modifier = Modifier.testTag("gallery-connect")) {
                    Icon(Icons.Rounded.Wifi, null)
                    Spacer(Modifier.width(8.dp))
                    Text("Connect over Wi-Fi")
                }
            }
            if (usbAvailable) {
                Spacer(Modifier.height(10.dp))
                FilledTonalButton(onClick = onConnectUsb, modifier = Modifier.testTag("gallery-connect-usb")) {
                    Icon(Icons.Rounded.Usb, null)
                    Spacer(Modifier.width(8.dp))
                    Text("Connect by USB")
                }
            }
        }
        Spacer(Modifier.height(NavBarClearance))
    }
    }
}
