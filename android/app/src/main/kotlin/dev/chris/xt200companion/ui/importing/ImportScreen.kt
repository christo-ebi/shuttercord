package dev.chris.xt200companion.ui.importing

import android.content.ActivityNotFoundException
import android.content.Intent
import android.text.format.Formatter
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.PauseCircleOutline
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularWavyProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.MediaAccess
import dev.chris.xt200companion.ui.components.rememberMediaAccessRequest
import dev.chris.xt200companion.ui.components.PictureAndText
import dev.chris.xt200companion.ui.components.ScreenTopBar
import dev.chris.xt200companion.ui.components.flowWidth
import androidx.compose.foundation.layout.ColumnScope
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.data.isVideoLocation
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.remember
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.lifecycle.compose.collectAsStateWithLifecycle

@Composable
fun ImportScreen(
    state: ImportState,
    cameras: CameraRepository,
    onStop: () -> Unit,
    onDone: () -> Unit,
    onBack: () -> Unit,
) {
    val destination = remember { cameras.destination() }
    val hero by cameras.hero.collectAsStateWithLifecycle()
    // Keep the screen (and with it the Wi-Fi link) awake while copying.
    val view = LocalView.current
    val running = state is ImportState.Running
    DisposableEffect(running) {
        view.keepScreenOn = running
        onDispose { view.keepScreenOn = false }
    }

    Scaffold(
        topBar = {
            ScreenTopBar("Import", "To $destination", onBack)
        },
    ) { padding ->
        AnimatedContent(
            targetState = state,
            contentKey = { it::class },
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "import",
            modifier = Modifier.padding(padding).fillMaxSize(),
        ) { s ->
            Column(
                Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .flowWidth()
                    .padding(horizontal = 24.dp, vertical = 16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                when (s) {
                    ImportState.Idle -> {}
                    is ImportState.Running -> Running(s, hero, onStop)
                    is ImportState.Done -> Finished(s, destination, cameras, onDone)
                    is ImportState.Failed -> Outcome(
                        MaterialShapes.Clover4Leaf.toShape(),
                        Icons.Rounded.ErrorOutline,
                        MaterialTheme.colorScheme.errorContainer,
                        MaterialTheme.colorScheme.onErrorContainer,
                        title = "Import interrupted",
                        body = s.message + if (s.copied > 0) "\n${photos(s.copied)} were saved before that." else "",
                    ) {
                        WideButton("Done", onDone)
                    }
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.Running(s: ImportState.Running, hero: ImageBitmap?, onStop: () -> Unit) {
    val progress by animateFloatAsState(s.progress, label = "progress")
    // The cookie turns slowly while files copy.
    val spin = rememberInfiniteTransition(label = "spin")
    val angle by spin.animateFloat(0f, 360f, infiniteRepeatable(tween(20_000, easing = LinearEasing)), label = "angle")
    PictureAndText({ Ring(progress, angle, hero) }) { RunningText(s, onStop) }
}

@Composable
private fun Ring(progress: Float, angle: Float, hero: ImageBitmap?) {
    Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(top = 8.dp).size(240.dp)) {
        CircularWavyProgressIndicator(progress = { progress }, modifier = Modifier.size(240.dp).testTag("import-progress"))
        Box(
            Modifier
                .size(176.dp)
                .graphicsLayer { rotationZ = angle }
                .clip(MaterialShapes.Cookie9Sided.toShape())
                .background(MaterialTheme.colorScheme.primaryContainer),
        ) {
            if (hero != null) {
                Image(
                    hero, null, contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize().graphicsLayer { rotationZ = -angle; scaleX = 1.45f; scaleY = 1.45f },
                )
            }
        }
    }
}

@Composable
private fun RunningText(s: ImportState.Running, onStop: () -> Unit) {
    Row(verticalAlignment = Alignment.Bottom) {
        Text("${s.done.coerceAtMost(s.count)}", style = MaterialTheme.typography.displayMediumEmphasized)
        Text(" of ${s.count}", style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Text(
        when {
            s.stopping -> "Stopping after this file…"
            s.name != null && s.fileTotal > 0 -> "Copying ${s.name}"
            else -> "Checking what's new on the card…"
        },
        style = MaterialTheme.typography.titleMedium,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Count("${s.copied}", "copied")
        Count("${s.skipped}", "already here")
        if (s.failed > 0) Count("${s.failed}", "failed")
    }
    Text(
        "Keep the camera on and nearby. You can leave this screen; the import carries on.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    OutlinedButton(onClick = onStop, enabled = !s.stopping) { Text("Stop") }
}

@Composable
private fun Count(value: String, label: String) {
    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.secondaryContainer) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(value, style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSecondaryContainer)
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSecondaryContainer)
        }
    }
}

@Composable
private fun ColumnScope.Finished(s: ImportState.Done, destination: String, cameras: CameraRepository, onDone: () -> Unit) {
    val context = LocalContext.current
    val access by cameras.mediaAccess.collectAsStateWithLifecycle()
    val askAccess = rememberMediaAccessRequest(cameras)
    val new = s.copied - s.earlier
    val title = when {
        s.stopped -> "Import stopped"
        new == 0 && s.failures.isEmpty() -> "Nothing new to import"
        else -> "${files(new, s.videos)} imported"
    }
    val body = buildList {
        if (new > 0) add("${Formatter.formatShortFileSize(context, s.bytes)} saved to $destination.")
        if (s.skipped > 0) add("${photos(s.skipped)} were already on this phone.")
        if (s.earlier > 0) {
            add(
                "${photos(s.earlier)} saved before the app was reinstalled were already here, so they were left as they were." +
                    if (access != MediaAccess.All) " Android hides them from the app; allow access to photos and videos and " +
                        "it spots them without downloading them again." else "",
            )
        }
        if (s.failures.isNotEmpty()) {
            add("${s.failures.size} could not be copied:")
            s.failures.take(5).forEach { add("${it.name}: ${it.reason}") }
            if (s.failures.size > 5) add("…and ${s.failures.size - 5} more.")
        }
    }.joinToString("\n")
    val ok = s.failures.isEmpty()
    Outcome(
        if (ok) MaterialShapes.Cookie9Sided.toShape() else MaterialShapes.Clover4Leaf.toShape(),
        if (s.stopped) Icons.Rounded.PauseCircleOutline else if (ok) Icons.Rounded.Check else Icons.Rounded.ErrorOutline,
        if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.errorContainer,
        if (ok) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onErrorContainer,
        title,
        body,
    ) {
        s.last?.let { uri ->
            WideButton("View in Photos") {
                val type = if (isVideoLocation(uri)) "video/*" else "image/*"
                val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri.toUri(), type)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                try {
                    context.startActivity(view)
                } catch (_: ActivityNotFoundException) {
                }
            }
        }
        if (s.earlier > 0 && access != MediaAccess.All) {
            OutlinedButton(onClick = askAccess, modifier = Modifier.fillMaxWidth().testTag("allow-media-access")) {
                Text("Allow access to photos")
            }
        }
        OutlinedButton(onClick = onDone, modifier = Modifier.fillMaxWidth()) { Text("Done") }
    }
}

private fun photos(n: Int) = if (n == 1) "1 photo" else "$n photos"

/** "1 photo", "2 videos", "3 files" (photos and videos together). */
private fun files(n: Int, videos: Int) = when (videos) {
    0 -> photos(n)
    n -> if (n == 1) "1 video" else "$n videos"
    else -> "$n files"
}

@Composable
private fun ColumnScope.Outcome(
    badge: Shape,
    icon: ImageVector,
    color: Color,
    onColor: Color,
    title: String,
    body: String,
    buttons: @Composable () -> Unit,
) = PictureAndText({
    Surface(shape = badge, color = color, modifier = Modifier.padding(top = 24.dp).size(112.dp)) {
        Box(contentAlignment = Alignment.Center) {
            Icon(icon, contentDescription = null, tint = onColor, modifier = Modifier.size(48.dp))
        }
    }
}) {
    Text(title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
    if (body.isNotEmpty()) {
        Text(body, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { buttons() }
}

@Composable
private fun WideButton(label: String, onClick: () -> Unit) {
    val height = ButtonDefaults.MediumContainerHeight
    Button(onClick = onClick, modifier = Modifier.fillMaxWidth().height(height), contentPadding = ButtonDefaults.contentPaddingFor(height)) {
        Text(label, style = ButtonDefaults.textStyleFor(height))
    }
}
