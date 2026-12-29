package dev.chris.xt200companion.ui.components

import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.IconButton
import androidx.compose.material3.MediumFlexibleTopAppBar
import androidx.compose.material3.TopAppBar
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.material3.ripple
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import kotlinx.coroutines.flow.map
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.graphics.shapes.RoundedPolygon

/** An icon in a Material shape (cookie, clover, flower…): the app's section badge. */
@Composable
fun ShapeBadge(
    icon: ImageVector,
    shape: RoundedPolygon,
    modifier: Modifier = Modifier,
    size: Dp = 44.dp,
    container: Color = MaterialTheme.colorScheme.primaryContainer,
    content: Color = MaterialTheme.colorScheme.onPrimaryContainer,
) {
    Box(
        modifier.size(size).clip(shape.toShape()).background(container),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = content, modifier = Modifier.size(size * 0.48f))
    }
}

/** Small all-caps label above a group of cards. */
@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text.uppercase(),
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.primary,
        modifier = modifier.padding(start = 8.dp, top = 8.dp, bottom = 2.dp),
    )
}

/** A rounded group of rows with hairlines between them. */
@Composable
fun GroupCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        shape = RoundedCornerShape(28.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(vertical = 6.dp), content = content)
    }
}

@Composable
fun GroupDivider() = HorizontalDivider(
    Modifier.padding(horizontal = 16.dp),
    color = MaterialTheme.colorScheme.surfaceContainerHighest,
)

/** One row of a [GroupCard]: shaped badge, title, subtitle, and an optional trailing part. */
@Composable
fun SettingRow(
    icon: ImageVector,
    shape: RoundedPolygon,
    title: String,
    subtitle: String? = null,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    trailing: @Composable (() -> Unit)? = if (onClick != null) {
        { Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant) }
    } else {
        null
    },
) {
    Row(
        modifier
            .fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ShapeBadge(icon, shape, size = 42.dp)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleMedium)
            if (subtitle != null) {
                Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        trailing?.invoke()
    }
}

/** A [SettingRow] with a switch; the whole row toggles. */
@Composable
fun SwitchSettingRow(
    icon: ImageVector,
    shape: RoundedPolygon,
    title: String,
    subtitle: String?,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
    tag: String,
) {
    SettingRow(
        icon, shape, title, subtitle,
        modifier = Modifier
            .toggleable(value = checked, role = Role.Switch, onValueChange = onChange)
            .testTag(tag),
        trailing = { Switch(checked = checked, onCheckedChange = null) },
    )
}

/** A label and a switch, the whole row toggles (inside cards). */
@Composable
fun SwitchRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit, tag: String) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            // The whole row is the touch target: at least 48 dp, not just the switch's height.
            .heightIn(min = 48.dp)
            .clip(MaterialTheme.shapes.small)
            .toggleable(value = checked, role = Role.Switch, onValueChange = onChange)
            .testTag(tag),
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = null)
    }
}

/** The photo, blurred and faded into the background: the backdrop behind heroes and the viewer. */
@Composable
fun PhotoBackdrop(image: ImageBitmap?, modifier: Modifier = Modifier, blur: Dp = 0.dp, alpha: Float = 0.7f) {
    Box(modifier) {
        if (image != null) {
            Image(
                image,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                alpha = alpha,
                modifier = Modifier.fillMaxSize().then(if (blur > 0.dp) Modifier.blur(blur) else Modifier),
            )
        }
        Box(
            Modifier.fillMaxSize().background(
                Brush.verticalGradient(
                    0f to MaterialTheme.colorScheme.background.copy(alpha = 0.2f),
                    0.45f to MaterialTheme.colorScheme.background.copy(alpha = 0.55f),
                    1f to MaterialTheme.colorScheme.background,
                ),
            ),
        )
    }
}

/** One destination of the floating navigation bar. */
data class NavItem(val label: String, val icon: ImageVector, val selectedIcon: ImageVector)

/**
 * The floating pill navigation bar. The selection indicator stretches towards the
 * new tab (its leading edge moves first, the trailing edge follows), then settles.
 * Slides away when [visible] is false (scrolling down). With [side] it stands upright
 * at the start edge instead (landscape and wide screens).
 */
@Composable
fun BoxScope.FloatingNavBar(
    items: List<NavItem>,
    selected: Int,
    visible: Boolean,
    side: Boolean = false,
    onSelect: (Int) -> Unit,
) {
    val haptics = LocalHapticFeedback.current
    AnimatedVisibility(
        visible,
        enter = (if (side) slideInHorizontally { -it * 2 } else slideInVertically { it * 2 }) + fadeIn(),
        exit = (if (side) slideOutHorizontally { -it * 2 } else slideOutVertically { it * 2 }) + fadeOut(),
        modifier = Modifier.align(if (side) Alignment.CenterStart else Alignment.BottomCenter),
    ) {
        Surface(
            shape = if (side) RoundedCornerShape(38.dp) else CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.94f),
            shadowElevation = 10.dp,
            modifier = if (side) {
                Modifier
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Start + WindowInsetsSides.Vertical))
                    .padding(horizontal = 12.dp, vertical = 12.dp)
                    .width(RailWidth)
                    .heightIn(max = 76.dp * items.size)
                    .fillMaxHeight()
                    .testTag("nav-bar")
            } else {
                Modifier
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp)
                    .widthIn(max = 560.dp)
                    .fillMaxWidth()
                    .height(76.dp)
                    .testTag("nav-bar")
            },
        ) {
            val length = remember { mutableIntStateOf(0) }
            val density = LocalDensity.current
            val slot = with(density) { (length.intValue / items.size.coerceAtLeast(1)).toDp() }
            val pill = if (side) 52.dp else 64.dp
            val target = slot * selected + if (side) 10.dp else (slot - pill) / 2
            // Different springs for the two edges make the pill stretch while it moves.
            val fast = spring<Dp>(dampingRatio = Spring.DampingRatioMediumBouncy, stiffness = Spring.StiffnessMediumLow)
            val slow = spring<Dp>(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessLow)
            val previous = remember { mutableIntStateOf(selected) }
            val forward = selected >= previous.intValue
            SideEffect { previous.intValue = selected }
            val lead by animateDpAsState(target, if (forward) slow else fast, label = "pill-lead")
            val end by animateDpAsState(target + if (side) 34.dp else pill, if (forward) fast else slow, label = "pill-end")
            Box(Modifier.fillMaxSize().onSizeChanged { length.intValue = if (side) it.height else it.width }) {
                if (length.intValue > 0) {
                    val indicator = Modifier.clip(CircleShape).background(MaterialTheme.colorScheme.primaryContainer)
                    if (side) {
                        Box(
                            Modifier
                                .align(Alignment.TopCenter)
                                .offset { IntOffset(0, lead.roundToPx()) }
                                .width(pill)
                                .height((end - lead).coerceAtLeast(20.dp))
                                .then(indicator),
                        )
                    } else {
                        Box(
                            Modifier
                                .offset { IntOffset(lead.roundToPx(), 10.dp.roundToPx()) }
                                .width((end - lead).coerceAtLeast(pill * 0.6f))
                                .height(34.dp)
                                .then(indicator),
                        )
                    }
                }
                @Composable
                fun Item(i: Int, item: NavItem, modifier: Modifier) {
                    val on = i == selected
                    val touches = remember { MutableInteractionSource() }
                    val pressed by touches.collectIsPressedAsState()
                    val press by animateFloatAsState(
                        if (pressed) 0.86f else 1f,
                        spring(dampingRatio = Spring.DampingRatioMediumBouncy, stiffness = Spring.StiffnessMedium),
                        label = "press",
                    )
                    Column(
                        // The whole slot takes the touch, but only the pill around the icon
                        // shows it: a ripple over the slot would end at hard straight edges.
                        modifier.selectable(on, interactionSource = touches, indication = null, role = Role.Tab) {
                            if (!on) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                            onSelect(i)
                        },
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Spacer(Modifier.height(10.dp))
                        Box(
                            Modifier.size(pill, 34.dp).clip(CircleShape).indication(rememberCentred(touches, pill, 34.dp), ripple()),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                if (on) item.selectedIcon else item.icon,
                                contentDescription = null,
                                modifier = Modifier.graphicsLayer { scaleX = press; scaleY = press },
                                tint = if (on) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Spacer(Modifier.height(4.dp))
                        Text(
                            item.label,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = if (on) FontWeight.SemiBold else FontWeight.Medium,
                            color = if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                }
                if (side) {
                    Column(Modifier.fillMaxSize()) {
                        items.forEachIndexed { i, item -> Item(i, item, Modifier.weight(1f).fillMaxWidth()) }
                    }
                } else {
                    Row(Modifier.fillMaxSize()) {
                        items.forEachIndexed { i, item -> Item(i, item, Modifier.weight(1f).fillMaxHeight()) }
                    }
                }
            }
        }
    }
}

/** [source]'s touches as if they landed in the middle of a [width] × [height] shape. */
@Composable
private fun rememberCentred(source: InteractionSource, width: Dp, height: Dp): InteractionSource {
    val centre = with(LocalDensity.current) { Offset(width.toPx() / 2, height.toPx() / 2) }
    return remember(source, centre) {
        object : InteractionSource {
            private val presses = mutableMapOf<PressInteraction.Press, PressInteraction.Press>()
            override val interactions = source.interactions.map { i ->
                // A release or cancel must name the press the ripple was given.
                when (i) {
                    is PressInteraction.Press -> PressInteraction.Press(centre).also { presses[i] = it }
                    is PressInteraction.Release -> presses.remove(i.press)?.let(PressInteraction::Release) ?: i
                    is PressInteraction.Cancel -> presses.remove(i.press)?.let(PressInteraction::Cancel) ?: i
                    else -> i
                }
            }
        }
    }
}

/** The side rail's width, without its margins. */
val RailWidth = 84.dp

/** Space the side rail takes from the start edge, margins included. */
val RailClearance = RailWidth + 24.dp

/** At most a comfortable reading width, centred: keeps wide screens from stretching lines and buttons. */
fun Modifier.readableWidth(max: Dp = 640.dp): Modifier =
    fillMaxWidth().wrapContentWidth(Alignment.CenterHorizontally).widthIn(max = max)

/** True on short windows (a phone in landscape), where tall headers waste the screen. */
@Composable
fun compactHeight(): Boolean = LocalConfiguration.current.screenHeightDp < 480

/**
 * A screen's title bar: the tall expressive one, or a plain one on short windows
 * (a phone in landscape), where the tall one would take half the screen.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ScreenTopBar(title: String, subtitle: String?, onBack: () -> Unit) {
    val back = @Composable {
        IconButton(onClick = onBack) {
            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
        }
    }
    if (compactHeight()) {
        TopAppBar(title = { Text(title) }, subtitle = { subtitle?.let { Text(it) } }, navigationIcon = back)
    } else {
        MediumFlexibleTopAppBar(title = { Text(title) }, subtitle = { subtitle?.let { Text(it) } }, navigationIcon = back)
    }
}

/**
 * A big picture (badge, progress ring) above the text, or beside it on short
 * windows so everything fits without scrolling.
 */
@Composable
fun ColumnScope.PictureAndText(picture: @Composable () -> Unit, text: @Composable ColumnScope.() -> Unit) {
    if (compactHeight()) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(32.dp, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            picture()
            Column(
                Modifier.weight(1f),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) { text() }
        }
    } else {
        picture()
        text()
    }
}

/** Content width for the single-column flows (pairing, import): wider on short windows, where text sits beside a picture. */
@Composable
fun Modifier.flowWidth(): Modifier = readableWidth(if (compactHeight()) 880.dp else 640.dp)

/** A movie's length or position: `0:03`, `12:40`, `1:02:03`. */
fun clockText(ms: Long): String {
    val s = (ms.coerceAtLeast(0) + 500) / 1000
    val (h, m, sec) = Triple(s / 3600, s / 60 % 60, s % 60)
    return if (h > 0) "%d:%02d:%02d".format(java.util.Locale.ROOT, h, m, sec) else "%d:%02d".format(java.util.Locale.ROOT, m, sec)
}
