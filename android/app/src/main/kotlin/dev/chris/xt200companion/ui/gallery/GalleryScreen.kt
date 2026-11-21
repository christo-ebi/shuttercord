package dev.chris.xt200companion.ui.gallery

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.SelectAll
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState

@Composable
fun GalleryScreen(
    cameras: CameraRepository,
    state: ConnectionState,
    onBack: () -> Unit,
    onOpen: (Int) -> Unit,
    onDownload: (List<Int>) -> Unit,
) {
    val count = (state as? ConnectionState.Connected)?.photoCount ?: 0
    // Handles of the selected photos; empty = not selecting.
    var selected by rememberSaveable { mutableStateOf(listOf<Int>()) }
    val selecting = selected.isNotEmpty()
    val haptics = LocalHapticFeedback.current
    fun toggle(handle: Int) {
        selected = if (handle in selected) selected - handle else selected + handle
    }
    BackHandler(enabled = selecting) { selected = emptyList() }

    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            MediumFlexibleTopAppBar(
                title = { Text(if (selecting) "${selected.size} selected" else "Gallery") },
                subtitle = {
                    Text(
                        when {
                            selecting -> "Tap photos to add or remove them"
                            count == 1 -> "1 photo · hold one to select"
                            else -> "$count photos · hold one to select"
                        },
                    )
                },
                navigationIcon = {
                    if (selecting) {
                        IconButton(onClick = { selected = emptyList() }) {
                            Icon(Icons.Rounded.Close, contentDescription = "Clear selection")
                        }
                    } else {
                        IconButton(onClick = onBack) {
                            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                        }
                    }
                },
                actions = {
                    if (selecting) {
                        IconButton(onClick = { selected = (1..count).toList() }) {
                            Icon(Icons.Rounded.SelectAll, contentDescription = "Select all")
                        }
                    }
                },
                scrollBehavior = scroll,
            )
        },
        floatingActionButton = {
            AnimatedVisibility(selecting, enter = scaleIn(), exit = scaleOut()) {
                ExtendedFloatingActionButton(
                    onClick = {
                        // Oldest first, the order they were taken.
                        onDownload(selected.sortedDescending())
                        selected = emptyList()
                    },
                    icon = { Icon(Icons.Rounded.Download, contentDescription = null) },
                    text = { Text(if (selected.size == 1) "Download 1 photo" else "Download ${selected.size} photos") },
                    modifier = Modifier.testTag("download-selected"),
                )
            }
        },
    ) { padding ->
        LazyVerticalGrid(
            columns = GridCells.Adaptive(112.dp),
            state = rememberLazyGridState(),
            contentPadding = PaddingValues(
                start = 12.dp,
                end = 12.dp,
                top = padding.calculateTopPadding() + 4.dp,
                bottom = padding.calculateBottomPadding() + 96.dp,
            ),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.fillMaxSize().testTag("gallery-grid"),
        ) {
            // Over Wi-Fi handle 1 is the newest photo.
            items((1..count).toList(), key = { it }) { handle ->
                Thumbnail(
                    cameras,
                    handle,
                    selected = handle in selected,
                    onClick = { if (selecting) toggle(handle) else onOpen(handle) },
                    onLongClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        toggle(handle)
                    },
                )
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Thumbnail(
    cameras: CameraRepository,
    handle: Int,
    selected: Boolean,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val image by produceState<ImageBitmap?>(cameras.cachedThumbnail(handle), handle) {
        if (value == null) value = cameras.thumbnail(handle)
    }
    val alpha by animateFloatAsState(if (image != null) 1f else 0f, label = "thumb")
    // Selected photos shrink into their cell and round off, like a pressed button.
    val inset by animateDpAsState(if (selected) 10.dp else 0.dp, label = "inset")
    val corner by animateDpAsState(if (selected) 20.dp else 12.dp, label = "corner")
    Box(
        Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(12.dp))
            .background(if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh)
            .combinedClickable(onClick = onClick, onLongClick = onLongClick)
            .semantics { this.selected = selected }
            .testTag("thumb-$handle"),
    ) {
        Box(Modifier.fillMaxSize().padding(inset).clip(RoundedCornerShape(corner))) {
            image?.let {
                Image(
                    bitmap = it,
                    contentDescription = "Photo $handle",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize().graphicsLayer { this.alpha = alpha },
                )
            }
        }
        AnimatedVisibility(selected, enter = scaleIn(), exit = scaleOut(), modifier = Modifier.align(Alignment.TopStart).padding(4.dp)) {
            Icon(
                Icons.Rounded.CheckCircle,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(24.dp).background(MaterialTheme.colorScheme.surface, CircleShape),
            )
        }
    }
}
