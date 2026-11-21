package dev.chris.xt200companion.ui.pairing

import androidx.compose.animation.AnimatedContent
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.data.PairingState
import dev.chris.xt200companion.ui.home.displayModel

@Composable
fun PairingScreen(
    state: PairingState,
    simulated: Boolean,
    onStart: () -> Unit,
    onRetry: () -> Unit,
    onDone: () -> Unit,
    onBack: () -> Unit,
) {
    Scaffold(
        topBar = {
            MediumFlexibleTopAppBar(
                title = { Text("Pair a camera") },
                subtitle = { if (simulated) Text("Simulated camera") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
            )
        },
    ) { padding ->
        AnimatedContent(
            targetState = state,
            contentKey = { it::class },
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "pairing",
            modifier = Modifier.padding(padding).fillMaxSize(),
        ) { s ->
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(24.dp),
            ) {
                when (s) {
                    PairingState.Ready -> Instructions(simulated, onStart)
                    is PairingState.Searching -> Searching(s.step, onBack)
                    is PairingState.Paired -> Outcome(
                        badge = MaterialShapes.Cookie9Sided.toShape(),
                        icon = Icons.Rounded.Check,
                        color = MaterialTheme.colorScheme.primary,
                        onColor = MaterialTheme.colorScheme.onPrimary,
                        title = "Paired with ${displayModel(s.camera.model)}",
                        body = "The camera's clock is set from this phone. From now on the app connects " +
                            "to it by itself; no need to pair again.",
                    ) {
                        WideButton("Done", onDone)
                    }
                    is PairingState.Failed -> Outcome(
                        badge = MaterialShapes.Clover4Leaf.toShape(),
                        icon = Icons.Rounded.ErrorOutline,
                        color = MaterialTheme.colorScheme.errorContainer,
                        onColor = MaterialTheme.colorScheme.onErrorContainer,
                        title = "Couldn't pair",
                        body = s.message,
                    ) {
                        WideButton("Try again", onRetry)
                        OutlinedButton(onClick = onBack, modifier = Modifier.fillMaxWidth()) { Text("Cancel") }
                    }
                }
            }
        }
    }
}

@Composable
private fun Instructions(simulated: Boolean, onStart: () -> Unit) {
    Badge(MaterialShapes.Cookie9Sided.toShape(), Icons.Rounded.Bluetooth, MaterialTheme.colorScheme.primaryContainer, MaterialTheme.colorScheme.onPrimaryContainer)
    Text(
        "Get the camera ready",
        style = MaterialTheme.typography.headlineSmall,
        textAlign = TextAlign.Center,
    )
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Step(1, "Turn the camera on and press MENU/OK.")
            Step(2, "Open SET UP → CONNECTION SETTING → Bluetooth SETTINGS → PAIRING REGISTRATION.")
            Step(3, "Leave the camera on that screen, keep it near the phone, then tap Start.")
            Step(4, "If the camera asks to set its clock from the phone, press OK on the camera.")
        }
    }
    if (simulated) {
        Text(
            "The simulated camera is always waiting on the pairing screen.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
    WideButton("Start", onStart)
}

@Composable
private fun Step(n: Int, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.Top) {
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.secondaryContainer, modifier = Modifier.size(28.dp)) {
            Box(contentAlignment = Alignment.Center) {
                Text("$n", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSecondaryContainer)
            }
        }
        Text(text, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun Searching(step: String, onCancel: () -> Unit) {
    Spacer(Modifier.height(48.dp))
    LoadingIndicator(Modifier.size(96.dp))
    AnimatedContent(targetState = step, transitionSpec = { fadeIn() togetherWith fadeOut() }, label = "step") {
        Text(it, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth())
    }
    Text(
        "Keep the camera on PAIRING REGISTRATION. Press OK on the camera if it asks.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    OutlinedButton(onClick = onCancel) { Text("Cancel") }
}

@Composable
private fun Outcome(
    badge: Shape,
    icon: ImageVector,
    color: Color,
    onColor: Color,
    title: String,
    body: String,
    buttons: @Composable () -> Unit,
) {
    Spacer(Modifier.height(24.dp))
    Badge(badge, icon, color, onColor)
    Text(title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
    Text(body, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { buttons() }
}

@Composable
private fun Badge(shape: Shape, icon: ImageVector, color: Color, onColor: Color) {
    Surface(shape = shape, color = color, modifier = Modifier.size(112.dp)) {
        Box(contentAlignment = Alignment.Center) {
            Icon(icon, contentDescription = null, tint = onColor, modifier = Modifier.size(48.dp))
        }
    }
}

@Composable
private fun WideButton(label: String, onClick: () -> Unit) {
    val height = ButtonDefaults.MediumContainerHeight
    Button(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().height(height),
        contentPadding = ButtonDefaults.contentPaddingFor(height),
    ) {
        Text(label, style = ButtonDefaults.textStyleFor(height))
    }
}
