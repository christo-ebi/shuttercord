package dev.chris.xt200companion.ui.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.BrightnessAuto
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.Contrast
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.LocationOn
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Science
import androidx.compose.material.icons.rounded.Wallpaper
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material.icons.rounded.WifiLock
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.Image
import androidx.compose.material.icons.rounded.Apps
import androidx.compose.ui.draw.scale
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import dev.chris.xt200companion.R
import dev.chris.xt200companion.data.AppIcon
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.BuildConfig
import dev.chris.xt200companion.core.SavedCamera
import dev.chris.xt200companion.data.AppSettings
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ColorSource
import dev.chris.xt200companion.data.Diagnostics
import androidx.compose.material.icons.rounded.BugReport
import dev.chris.xt200companion.data.FolderLayout
import dev.chris.xt200companion.data.MediaRoot
import dev.chris.xt200companion.data.PRESET_SEEDS
import dev.chris.xt200companion.data.PhotoSize
import dev.chris.xt200companion.data.MediaAccess
import dev.chris.xt200companion.ui.components.rememberMediaAccessRequest
import androidx.compose.material.icons.rounded.PhotoLibrary
import dev.chris.xt200companion.data.SaveTarget
import dev.chris.xt200companion.data.ThemeMode
import dev.chris.xt200companion.data.describe
import dev.chris.xt200companion.data.modelName
import dev.chris.xt200companion.link.staysOnHomeWifi
import dev.chris.xt200companion.ui.NavBarClearance
import dev.chris.xt200companion.ui.components.readableWidth
import dev.chris.xt200companion.ui.RefreshRate
import dev.chris.xt200companion.ui.components.GroupCard
import dev.chris.xt200companion.ui.components.GroupDivider
import dev.chris.xt200companion.ui.components.SectionLabel
import dev.chris.xt200companion.ui.components.SettingRow
import dev.chris.xt200companion.ui.components.ShapeBadge
import dev.chris.xt200companion.ui.components.SwitchSettingRow
import dev.chris.xt200companion.ui.home.ClockState
import dev.chris.xt200companion.ui.home.HomeActions
import dev.chris.xt200companion.ui.home.LocationState
import dev.chris.xt200companion.ui.theme.schemeFromSeed

@Composable
fun SettingsScreen(
    cameras: CameraRepository,
    settings: AppSettings,
    saved: SavedCamera?,
    simulated: Boolean,
    clock: ClockState,
    location: LocationState,
    actions: HomeActions,
    onForget: () -> Unit,
    onLinkWifi: () -> Unit,
    onUseSimulator: (Boolean) -> Unit,
) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val appearance by settings.appearance.collectAsStateWithLifecycle()
    val icon by settings.icon.collectAsStateWithLifecycle()
    val saving by settings.saving.collectAsStateWithLifecycle()
    var sheet by rememberSaveable { mutableStateOf<String?>(null) } // "photos" | "videos"
    var confirmForget by rememberSaveable { mutableStateOf(false) }
    var licences by rememberSaveable { mutableStateOf(false) }
    var confirmForgetImported by rememberSaveable { mutableStateOf(false) }

    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .readableWidth(720.dp)
            .statusBarsPadding()
            .padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            "Settings",
            style = MaterialTheme.typography.displaySmallEmphasized,
            modifier = Modifier.padding(start = 8.dp, top = 16.dp, bottom = 4.dp),
        )

        SectionLabel("Appearance")
        GroupCard {
            SettingRow(Icons.Rounded.DarkMode, MaterialShapes.Cookie9Sided, "Theme", appearance.mode.label())
            ThemePicker(appearance.mode) { m -> settings.update { it.copy(mode = m) } }
            AnimatedVisibility(appearance.mode == ThemeMode.System) {
                SwitchSettingRow(
                    Icons.Rounded.Contrast, MaterialShapes.Clover4Leaf,
                    "Black when the phone is dark", "True black for OLED screens at night",
                    appearance.blackWhenDark, { on -> settings.update { it.copy(blackWhenDark = on) } }, "black-when-dark",
                )
            }
            GroupDivider()
            SettingRow(
                Icons.Rounded.Palette, MaterialShapes.Flower, "Colours",
                when (appearance.source) {
                    ColorSource.Photo -> "From your latest photo"
                    ColorSource.Wallpaper -> "From your wallpaper"
                    ColorSource.Preset -> "Fixed palette"
                },
            )
            ColourPicker(appearance.source, appearance.preset, appearance.photoSeed) { source, preset ->
                settings.update { it.copy(source = source, preset = preset ?: it.preset) }
            }
            GroupDivider()
            SettingRow(Icons.Rounded.Apps, MaterialShapes.Puffy, "App icon", "${icon.label} · the home screen changes when you leave the app")
            IconPicker(icon) { picked ->
                settings.setIcon(picked)
                activity?.let(picked::useOnSplashScreen)
            }
            GroupDivider()
            val view = LocalView.current
            val fastest = remember(view.display) { view.display?.let(RefreshRate::fastestMode)?.refreshRate?.let(Math::round) }
            SwitchSettingRow(
                Icons.Rounded.Speed, MaterialShapes.Burst,
                "Smooth motion",
                // The phone may cap apps below the screen's top rate (e.g. 120 of 144 Hz).
                if (fastest != null && fastest > 61) "As fast as the phone allows apps (screen: up to $fastest Hz) · a little more battery"
                else "This screen runs at ${fastest ?: 60} Hz",
                appearance.smoothMotion, { on -> settings.update { it.copy(smoothMotion = on) } }, "smooth-motion",
            )
        }

        SectionLabel("Saving")
        GroupCard {
            SettingRow(
                Icons.Rounded.Folder, MaterialShapes.Pentagon, "Photos", saving.photos.describe(saving.layout),
                onClick = { sheet = "photos" }, modifier = Modifier.testTag("save-photos"),
            )
            GroupDivider()
            SettingRow(
                Icons.Rounded.Movie, MaterialShapes.Puffy, "Videos",
                saving.videos?.describe(saving.layout, video = true)
                    ?: ("Same as photos · " + saving.photos.describe(saving.layout, video = true)),
                onClick = { sheet = "videos" },
            )
            GroupDivider()
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Photo size", style = MaterialTheme.typography.titleMedium)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (size in PhotoSize.entries) {
                        FilterChip(
                            selected = saving.photoSize == size,
                            onClick = { settings.updateSaving { it.copy(photoSize = size) } },
                            label = { Text(if (size == PhotoSize.PhoneSized) "Phone-sized (about 2 MP)" else size.label) },
                            shape = CircleShape,
                            modifier = Modifier.testTag("photo-size-${size.name}"),
                        )
                    }
                }
                Text(
                    when (saving.photoSize) {
                        PhotoSize.Original -> "Full-size JPEGs, as the camera took them"
                        PhotoSize.PhoneSized -> "The camera's own smaller copy, about 0.5 MB, saved as DSCF0048_S.JPG. " +
                            "Over Wi-Fi only; RAW files, videos and USB imports stay original."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            GroupDivider()
            val imported by cameras.imported.collectAsStateWithLifecycle()
            SettingRow(
                Icons.Rounded.History, MaterialShapes.Cookie9Sided, "Forget import history",
                if (imported.isEmpty()) "Nothing imported yet" else "${imported.size} files remembered · \"Import new\" skips them",
                onClick = { confirmForgetImported = true },
                modifier = Modifier.testTag("forget-imported"),
            )
            GroupDivider()
            val access by cameras.mediaAccess.collectAsStateWithLifecycle()
            val askAccess = rememberMediaAccessRequest(cameras)
            SettingRow(
                Icons.Rounded.PhotoLibrary, MaterialShapes.Flower, "Copies from before a reinstall",
                when (access) {
                    MediaAccess.None -> "Android hides them from a reinstalled app · tap to allow access to photos and videos, " +
                        "so they aren't downloaded again and saved videos play"
                    MediaAccess.Selected -> "Only the photos you picked are visible · tap to allow all"
                    MediaAccess.All -> "Recognised · the app can see every photo and video (change in Android settings)"
                },
                onClick = askAccess,
                modifier = Modifier.testTag("media-access"),
            )
            GroupDivider()
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Inside it", style = MaterialTheme.typography.titleMedium)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (l in FolderLayout.entries) {
                        FilterChip(
                            selected = saving.layout == l,
                            onClick = { settings.updateSaving { it.copy(layout = l) } },
                            label = { Text(l.label()) },
                            shape = CircleShape,
                        )
                    }
                }
                Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    Text(
                        saving.photos.describe(saving.layout) + "/DSCF0048.JPG",
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                        modifier = Modifier.fillMaxWidth().padding(12.dp),
                    )
                }
            }
        }

        SectionLabel("Camera")
        GroupCard {
            SettingRow(
                Icons.Rounded.CameraAlt, MaterialShapes.Cookie9Sided,
                saved?.let { modelName(it.model) } ?: "No camera paired",
                saved?.let { "Firmware ${it.firmware} · ${it.wifiSsid}" } ?: "Pair from Home",
            )
            GroupDivider()
            val homeWifi = remember { staysOnHomeWifi(context) }
            SettingRow(
                Icons.Rounded.Wifi, MaterialShapes.Burst, "Home Wi-Fi while connected",
                homeWifiNote(homeWifi),
                modifier = Modifier.testTag("home-wifi"),
            )
            val access = cameras.wifiAccess
            if (saved != null && !simulated && access.supported) {
                val linkedSsids by access.linked.collectAsStateWithLifecycle()
                val linked = saved.wifiSsid in linkedSsids
                SwitchSettingRow(
                    Icons.Rounded.WifiLock, MaterialShapes.Pentagon, "Connect without asking",
                    if (linked) "The camera's Wi-Fi is linked to this app · Android doesn't ask"
                    else "Link the camera's Wi-Fi once so Android stops asking · camera on and nearby",
                    linked, { on -> if (on) onLinkWifi() else access.unlink(saved.wifiSsid) }, "settings-link-wifi",
                )
            }
            GroupDivider()
            SwitchSettingRow(
                Icons.Rounded.Schedule, MaterialShapes.Clover4Leaf, "Set the clock on connect",
                "Uses this phone's time", clock.onConnect, actions.onClockOnConnect, "settings-clock",
            )
            SwitchSettingRow(
                Icons.Rounded.LocationOn, MaterialShapes.Flower, "Share location",
                "Geotag photos as you shoot", location.on, actions.onShareLocation, "settings-location",
            )
            GroupDivider()
            SwitchSettingRow(
                Icons.Rounded.Science, MaterialShapes.Puffy, "Simulated camera",
                "Try the app without a camera", simulated, onUseSimulator, "settings-simulator",
            )
            if (saved != null) {
                GroupDivider()
                SettingRow(
                    Icons.Rounded.DeleteOutline, MaterialShapes.Pentagon, "Forget this camera",
                    "Pair again to use it", onClick = { confirmForget = true },
                )
            }
        }

        SectionLabel("About")
        GroupCard {
            SettingRow(
                Icons.Rounded.Info, MaterialShapes.Cookie9Sided, "ShutterCord",
                "Version ${BuildConfig.VERSION_NAME} · not affiliated with FUJIFILM",
            )
            GroupDivider()
            SettingRow(
                Icons.Rounded.BugReport, MaterialShapes.Puffy, "Share diagnostics",
                "The app's log, to send when something goes wrong",
                onClick = { shareDiagnostics(context, cameras, saved, simulated, settings) },
                modifier = Modifier.testTag("share-diagnostics"),
            )
            GroupDivider()
            SettingRow(Icons.Rounded.AutoAwesome, MaterialShapes.Flower, "Open-source licences", onClick = { licences = true })
        }
        Spacer(Modifier.height(NavBarClearance))
    }

    sheet?.let { which ->
        SaveLocationSheet(
            title = if (which == "photos") "Save photos to" else "Save videos to",
            current = if (which == "photos") saving.photos else saving.videos,
            allowSameAsPhotos = which == "videos",
            onPick = { target ->
                settings.updateSaving {
                    if (which == "photos") it.copy(photos = target ?: it.photos) else it.copy(videos = target)
                }
            },
            onDismiss = { sheet = null },
        )
    }

    if (confirmForget) {
        AlertDialog(
            onDismissRequest = { confirmForget = false },
            title = { Text("Forget this camera?") },
            text = { Text("This phone stops connecting to it. To use it again, pair it again from the camera's PAIRING REGISTRATION screen.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmForget = false
                    onForget()
                }) { Text("Forget") }
            },
            dismissButton = { TextButton(onClick = { confirmForget = false }) { Text("Cancel") } },
        )
    }
    if (confirmForgetImported) {
        AlertDialog(
            onDismissRequest = { confirmForgetImported = false },
            title = { Text("Forget import history?") },
            text = { Text("\"Import new photos\" will then copy every file that isn't on this phone, including ones you deleted here.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmForgetImported = false
                    cameras.forgetImported()
                }) { Text("Forget") }
            },
            dismissButton = { TextButton(onClick = { confirmForgetImported = false }) { Text("Cancel") } },
        )
    }
    if (licences) {
        AlertDialog(
            onDismissRequest = { licences = false },
            title = { Text("Open-source licences") },
            text = {
                Text(
                    "Poppins — SIL Open Font License 1.1\n" +
                        "Material Color Utilities (MaterialKolor port) — Apache 2.0\n" +
                        "AndroidX (including Media3), Jetpack Compose, Kotlin — Apache 2.0\n" +
                        "UniFFI — MPL 2.0, source at github.com/mozilla/uniffi-rs\n" +
                        "nusb, tokio and the other Rust crates — mostly MIT / Apache 2.0\n" +
                        "JNA — Apache 2.0\n\n" +
                        "The camera protocol was written from captures of the camera itself; no FUJIFILM code is used.",
                )
            },
            confirmButton = { TextButton(onClick = { licences = false }) { Text("Close") } },
        )
    }
}

/** Build the diagnostics report (header: connection and settings, no photo or location data) and share it. */
private fun shareDiagnostics(context: Context, cameras: CameraRepository, saved: SavedCamera?, simulated: Boolean, settings: AppSettings) {
    val a = settings.appearance.value
    val s = settings.saving.value
    val summary = listOf(
        "Camera: " + (saved?.let { "${it.model}, firmware ${it.firmware}" } ?: "none paired") + if (simulated) " (simulator)" else "",
        "Connection: ${cameras.state.value::class.simpleName}",
        "USB: ${cameras.usb.camera.value::class.simpleName}",
        "Dual Wi-Fi (home + camera): ${staysOnHomeWifi(context) ?: "unknown"}",
        "Camera Wi-Fi linked (no Android dialog): " + (saved?.let { it.wifiSsid in cameras.wifiAccess.linked.value } ?: false),
        "Location sharing: ${cameras.locationShare.value::class.simpleName}",
        "Theme: ${a.mode}, colours ${a.source}",
        "Saving: photos ${s.photos.describe(s.layout)}, videos ${s.videos?.describe(s.layout, video = true) ?: "with photos"}",
    )
    runCatching { Diagnostics.share(context, Diagnostics.report(context, summary)) }
        .onFailure { cameras.say("Couldn't create the diagnostics file: ${it.message}") }
}

private fun homeWifiNote(stays: Boolean?) = when (stays) {
    true -> "Stays connected · this phone can be on two Wi-Fi networks at once"
    false -> "Drops while the camera is connected · the phone uses mobile data meanwhile, then rejoins"
    null -> "This phone doesn't say whether it can stay connected"
}

private fun ThemeMode.label() = when (this) {
    ThemeMode.System -> "Follows the phone"
    ThemeMode.Light -> "Light"
    ThemeMode.Dark -> "Dark"
    ThemeMode.Black -> "Black · for OLED screens"
}

private fun FolderLayout.label() = when (this) {
    FolderLayout.ByDay -> "By day"
    FolderLayout.ByMonth -> "By month"
    FolderLayout.Flat -> "One folder"
}

/** System / Light / Dark / Black as a connected button group. */
@Composable
private fun ThemePicker(mode: ThemeMode, onPick: (ThemeMode) -> Unit) {
    val options = listOf(
        Triple(ThemeMode.System, "System", Icons.Rounded.BrightnessAuto),
        Triple(ThemeMode.Light, "Light", Icons.Rounded.LightMode),
        Triple(ThemeMode.Dark, "Dark", Icons.Rounded.DarkMode),
        Triple(ThemeMode.Black, "Black", Icons.Rounded.Contrast),
    )
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
    ) {
        options.forEachIndexed { i, (m, label, icon) ->
            ToggleButton(
                checked = mode == m,
                onCheckedChange = { onPick(m) },
                shapes = when (i) {
                    0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
                    options.lastIndex -> ButtonGroupDefaults.connectedTrailingButtonShapes()
                    else -> ButtonGroupDefaults.connectedMiddleButtonShapes()
                },
                modifier = Modifier.weight(1f).testTag("theme-${m.name.lowercase()}"),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 4.dp),
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(icon, null, modifier = Modifier.size(18.dp))
                    Text(label, style = MaterialTheme.typography.labelMedium)
                }
            }
        }
    }
}

/** Photo, wallpaper, and four fixed palettes as swatches. */
@Composable
private fun ColourPicker(source: ColorSource, preset: Int, photoSeed: Int?, onPick: (ColorSource, Int?) -> Unit) {
    Row(
        Modifier
            .horizontalScroll(rememberScrollState())
            .padding(start = 74.dp, end = 16.dp, bottom = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Swatch(photoSeed ?: PRESET_SEEDS[0], source == ColorSource.Photo, Icons.Rounded.PhotoLibrary, "Latest photo") {
            onPick(ColorSource.Photo, null)
        }
        Swatch(null, source == ColorSource.Wallpaper, Icons.Rounded.Wallpaper, "Wallpaper") { onPick(ColorSource.Wallpaper, null) }
        PRESET_SEEDS.forEachIndexed { i, seed ->
            Swatch(seed, source == ColorSource.Preset && preset == i, null, "Palette ${i + 1}") { onPick(ColorSource.Preset, i) }
        }
    }
}

/** The launcher icons side by side, as the launcher shows them. */
@Composable
private fun IconPicker(current: AppIcon, onPick: (AppIcon) -> Unit) {
    Row(
        Modifier.padding(start = 74.dp, end = 16.dp, bottom = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        for (icon in AppIcon.entries) {
            val selected = icon == current
            Column(
                Modifier
                    .clip(RoundedCornerShape(18.dp))
                    .selectable(selected, role = Role.RadioButton) { if (!selected) onPick(icon) }
                    .testTag("app-icon-${icon.name}")
                    .padding(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    Modifier
                        .size(64.dp)
                        .border(3.dp, if (selected) MaterialTheme.colorScheme.primary else Color.Transparent, CircleShape)
                        .padding(5.dp)
                        .clip(CircleShape)
                        .background(colorResource(R.color.ic_launcher_background)),
                    contentAlignment = Alignment.Center,
                ) {
                    // An adaptive icon's layers are 108 dp, of which the launcher shows the middle 72.
                    Image(painterResource(icon.foreground), null, Modifier.fillMaxSize().scale(1.5f))
                }
                Text(icon.label, style = MaterialTheme.typography.labelMedium)
            }
        }
    }
}

/** A round swatch showing a palette's primary, container and tertiary colours. */
@Composable
private fun Swatch(seed: Int?, selected: Boolean, icon: ImageVector?, label: String, onClick: () -> Unit) {
    val scheme = remember(seed) { seed?.let { schemeFromSeed(it, dark = true) } }
    val corner by animateDpAsState(if (selected) 14.dp else 22.dp, label = "swatch")
    Box(
        Modifier
            .size(44.dp)
            .clip(RoundedCornerShape(corner))
            .then(
                if (selected) Modifier.border(BorderStroke(3.dp, MaterialTheme.colorScheme.primary), RoundedCornerShape(corner)) else Modifier,
            )
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .testTag("swatch-$label"),
        contentAlignment = Alignment.Center,
    ) {
        if (scheme != null) {
            Column(Modifier.fillMaxSize()) {
                Box(Modifier.weight(1f).fillMaxWidth().background(scheme.primary))
                Row(Modifier.weight(1f)) {
                    Box(Modifier.weight(1f).fillMaxSize().background(scheme.primaryContainer))
                    Box(Modifier.weight(1f).fillMaxSize().background(scheme.tertiary))
                }
            }
        } else {
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surfaceContainerHighest))
        }
        if (icon != null) {
            Box(Modifier.size(26.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.35f)), contentAlignment = Alignment.Center) {
                Icon(icon, contentDescription = label, tint = Color.White, modifier = Modifier.size(16.dp))
            }
        }
    }
}

/** Pictures, the camera folder, or any folder; for videos also "same as photos". */
@Composable
private fun SaveLocationSheet(
    title: String,
    current: SaveTarget?,
    allowSameAsPhotos: Boolean,
    onPick: (SaveTarget?) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri != null) {
            context.contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
            onPick(SaveTarget.Folder(uri.toString(), folderLabel(context, uri)))
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                ShapeBadge(Icons.Rounded.Folder, MaterialShapes.Pentagon, size = 52.dp)
                Column {
                    Text(title, style = MaterialTheme.typography.headlineSmall)
                    Text("New imports go here; earlier ones stay put", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Spacer(Modifier.height(12.dp))
            val options = buildList {
                if (allowSameAsPhotos) add(Triple<SaveTarget?, String, String>(null, "Same as photos", "Videos go wherever photos go"))
                add(Triple(SaveTarget.Media(MediaRoot.Pictures), "Pictures", if (allowSameAsPhotos) "Movies/X-T200" else "Pictures/X-T200 · default"))
                add(Triple(SaveTarget.Media(MediaRoot.Camera), "Camera folder", "DCIM/X-T200 · next to your phone's photos"))
            }
            val folder = current as? SaveTarget.Folder
            val count = options.size + 1
            options.forEachIndexed { i, (target, label, sub) ->
                Choice(label, sub, current == target, shapeFor(i, count), null) {
                    onPick(target)
                    onDismiss()
                }
            }
            Choice(
                "Choose a folder…",
                folder?.label ?: "Any folder, including an SD card or USB drive",
                folder != null,
                shapeFor(count - 1, count),
                Icons.Rounded.FolderOpen,
            ) { pickFolder.launch(null) }
            Spacer(Modifier.height(12.dp))
            Button(onClick = onDismiss, modifier = Modifier.fillMaxWidth()) { Text("Done") }
        }
    }
}

private fun shapeFor(i: Int, count: Int) = RoundedCornerShape(
    topStart = if (i == 0) 22.dp else 6.dp, topEnd = if (i == 0) 22.dp else 6.dp,
    bottomStart = if (i == count - 1) 22.dp else 6.dp, bottomEnd = if (i == count - 1) 22.dp else 6.dp,
)

@Composable
private fun Choice(label: String, sub: String, selected: Boolean, shape: RoundedCornerShape, trailing: ImageVector?, onClick: () -> Unit) {
    Surface(
        shape = shape,
        color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick).testTag("choice-$label"),
    ) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            RadioButton(selected = selected, onClick = onClick)
            Column(Modifier.weight(1f).padding(start = 4.dp)) {
                Text(label, style = MaterialTheme.typography.titleMedium)
                Text(sub, style = MaterialTheme.typography.bodySmall)
            }
            if (trailing != null) Icon(trailing, null)
            Spacer(Modifier.width(4.dp))
        }
    }
}

/** "Internal storage › Photos/Fuji" style label for a picked tree. */
private fun folderLabel(context: Context, tree: Uri): String {
    val id = runCatching { DocumentsContract.getTreeDocumentId(tree) }.getOrNull() ?: return tree.toString()
    val (volume, path) = id.split(':', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
    val where = if (volume == "primary") "Internal storage" else "SD card"
    return if (path.isEmpty()) where else "$where / $path"
}
