package dev.chris.xt200companion.ui.viewer

import androidx.compose.animation.Crossfade
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.core.PhotoInfo

@Composable
fun ViewerScreen(
    cameras: CameraRepository,
    state: ConnectionState,
    start: Int,
    onBack: () -> Unit,
) {
    val count = (state as? ConnectionState.Connected)?.photoCount ?: 0
    val pager = rememberPagerState(initialPage = (start - 1).coerceAtLeast(0)) { count }
    val handle = pager.currentPage + 1
    val info by produceState<PhotoInfo?>(null, handle) { value = cameras.photo(handle) }
    Scaffold(
        containerColor = Color.Black,
        topBar = {
            TopAppBar(
                title = { Text(info?.name ?: "") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = Color.Black.copy(alpha = 0.4f),
                    titleContentColor = Color.White,
                    navigationIconContentColor = Color.White,
                ),
            )
        },
    ) { _ ->
        HorizontalPager(pager, beyondViewportPageCount = 1, modifier = Modifier.fillMaxSize()) { page ->
            Page(cameras, page + 1)
        }
    }
}

@Composable
private fun Page(cameras: CameraRepository, handle: Int) {
    // The cached thumbnail shows at once; the phone-sized copy replaces it when it arrives.
    val preview by produceState<ImageBitmap?>(null, handle) { value = cameras.preview(handle) }
    val shown = preview ?: cameras.cachedThumbnail(handle)
    Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
        Crossfade(shown, label = "photo") { image ->
            if (image != null) {
                Image(
                    image,
                    contentDescription = "Photo $handle",
                    contentScale = ContentScale.Fit,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        if (preview == null) LoadingIndicator()
    }
}
