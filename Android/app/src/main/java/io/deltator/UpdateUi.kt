package io.deltator

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.deltator.ui.DeltaTor
import kotlinx.coroutines.delay

internal class UpdateRequest(val installToken: String? = null)

private val UpdateState.summary: String get() = when (phase) {
    UpdatePhase.DOWNLOADING -> progress?.let { "Downloading · ${(it * 100).toInt()}%" } ?: "Downloading…"
    UpdatePhase.FAILED -> "Download failed · Retry"
    UpdatePhase.READY -> if (error.isBlank()) "Ready to install" else "Retry installation"
    UpdatePhase.INSTALLING -> "Waiting for Android…"
    UpdatePhase.IDLE -> when {
        checking -> "Checking…"
        checkError.isNotBlank() -> "Check failed · Retry"
        else -> "Check for updates"
    }
}

@Composable
internal fun UpdateMenuRow(onTap: () -> Unit) {
    val update by ReleaseChecker.state.collectAsStateWithLifecycle()
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onTap).padding(horizontal = 20.dp, vertical = 16.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("APP UPDATES", color = DeltaTor.Text, style = MaterialTheme.typography.labelSmall)
            Text("Installed · v${BuildConfig.VERSION_NAME}", color = DeltaTor.Muted, style = MaterialTheme.typography.bodySmall)
        }
        Text(update.summary, color = if (update.release != null) DeltaTor.GreenLight else DeltaTor.AccentLight,
            style = MaterialTheme.typography.bodySmall)
    }
    DividerLine()
}

@Composable
internal fun UpdateBanner(onTap: () -> Unit, modifier: Modifier = Modifier) {
    val update by ReleaseChecker.state.collectAsStateWithLifecycle()
    val asset = update.release ?: return
    val accent = if (update.error.isBlank()) DeltaTor.GreenLight else DeltaTor.AmberLight
    val shape = RoundedCornerShape(14.dp)
    Row(
        modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(shape).background(DeltaTor.SurfaceAlt)
            .border(1.dp, accent.copy(alpha = 0.5f), shape).clickable(onClick = onTap)
            .heightIn(min = 48.dp).padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Text("UPDATE  v${asset.version}", style = MaterialTheme.typography.bodySmall,
            color = accent, fontWeight = FontWeight.Bold)
        Text(update.summary, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodySmall,
            color = DeltaTor.Text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text("›", style = MaterialTheme.typography.titleLarge, color = accent)
    }
}

/** Lives above navigation, so a notification always opens the same controls, even over the log. */
@Composable
internal fun UpdateHost(request: UpdateRequest?, onConsumed: () -> Unit) {
    val context = LocalContext.current
    val update by ReleaseChecker.state.collectAsStateWithLifecycle()
    val asset = update.release
    var open by rememberSaveable { mutableStateOf(false) }
    var dismissed by remember { mutableStateOf<String?>(null) }
    var installToken by rememberSaveable { mutableStateOf<String?>(null) }
    var permissionToken by rememberSaveable { mutableStateOf<String?>(null) }
    var allowed by remember { mutableStateOf(ReleaseInstaller.canInstall(context)) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        allowed = ReleaseInstaller.canInstall(context)
        if (allowed) installToken = permissionToken
        else ReleaseChecker.failure(context, "Permission was not granted. The APK is still available.")
        permissionToken = null
    }
    LifecycleStartEffect(Unit) {
        dismissed = null
        allowed = ReleaseInstaller.canInstall(context)
        onStopOrDispose { }
    }
    LaunchedEffect(request) {
        if (request != null) {
            open = true
            installToken = request.installToken
            onConsumed()
        }
    }
    // A cold notification tap may precede the disk read. Consume it once, for that exact file.
    LaunchedEffect(installToken, asset, update.phase, update.checking) {
        val token = installToken ?: return@LaunchedEffect
        allowed = ReleaseInstaller.canInstall(context)
        when (update.installAction(token, allowed)) {
            InstallAction.WAIT_FOR_DISK -> return@LaunchedEffect
            InstallAction.INSTALL -> ReleaseChecker.install(context, requireNotNull(asset))
            InstallAction.REQUEST_PERMISSION, InstallAction.SHOW_UPDATE -> open = true
        }
        installToken = null
    }

    val prompt = update.promptKey
    if (!open && (prompt == null || dismissed == prompt)) return
    val close = {
        dismissed = prompt
        open = false
        installToken = null
    }
    var stalled by remember(update.phase) { mutableStateOf(false) }
    if (update.phase == UpdatePhase.INSTALLING) {
        LaunchedEffect(Unit) {
            delay(20_000)
            stalled = true
        }
    }
    Dialog(onDismissRequest = close) {
        val shape = RoundedCornerShape(22.dp)
        Column(
            Modifier.fillMaxWidth().clip(shape).background(DeltaTor.Surface)
                .border(1.dp, DeltaTor.BorderLight, shape).verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text("APP UPDATES", modifier = Modifier.weight(1f), color = DeltaTor.GreenLight,
                    style = MaterialTheme.typography.labelSmall)
                if (update.needsAttention) {
                    TextButton(enabled = !update.checking, onClick = { ReleaseChecker.refresh(context, force = true) }) {
                        Text(if (update.checking) "Checking…" else "Check now", color = DeltaTor.AccentLight)
                    }
                }
            }
            Text(asset?.let { "DeltaTorX ${it.version}" } ?: "DeltaTorX ${BuildConfig.VERSION_NAME}",
                style = MaterialTheme.typography.headlineMedium, color = DeltaTor.Text)
            val details = when (update.phase) {
                UpdatePhase.IDLE -> when {
                    update.checking -> "Checking GitHub for a newer release…"
                    update.checkError.isNotBlank() -> update.checkError
                    else -> "You have the latest version."
                }
                UpdatePhase.DOWNLOADING -> update.summary
                UpdatePhase.READY -> if (allowed) "The update is downloaded. Confirm installation in Android."
                    else "Allow DeltaTorX to install apps from this source, then return to finish the update."
                UpdatePhase.INSTALLING -> "Preparing the update. Confirm installation in Android."
                UpdatePhase.FAILED -> "The new version is still available."
            }
            Text(details, style = MaterialTheme.typography.bodyMedium, color = DeltaTor.Text)
            if (asset != null && update.checkError.isNotBlank()) {
                Text("Could not check for a newer version. Showing the saved update.",
                    style = MaterialTheme.typography.bodySmall, color = DeltaTor.AmberLight)
            }
            if (update.error.isNotBlank()) {
                Text(update.error, style = MaterialTheme.typography.bodyMedium, color = DeltaTor.AmberLight)
            }
            when (update.phase) {
                UpdatePhase.IDLE -> if (!update.checking) {
                    NoticeButton("CHECK NOW") { ReleaseChecker.refresh(context, force = true) }
                }
                UpdatePhase.DOWNLOADING -> {
                    val progress = update.progress
                    if (progress != null) LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth())
                    else LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                UpdatePhase.READY -> if (asset != null) {
                    if (allowed) {
                        NoticeButton("INSTALL UPDATE") { installToken = asset.installToken }
                    } else {
                        NoticeButton("OPEN SETTINGS") {
                            permissionToken = asset.installToken
                            try {
                                permission.launch(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                    Uri.parse("package:${context.packageName}")))
                            } catch (e: Exception) {
                                permissionToken = null
                                ReleaseChecker.failure(context, "Could not open settings. Allow installation in Android settings.")
                            }
                        }
                    }
                }
                UpdatePhase.INSTALLING -> if (stalled) {
                    NoticeButton("RESET INSTALLER") {
                        ReleaseInstaller.abandon(context, "Installer reset. Tap Install to try again.")
                    }
                } else LinearProgressIndicator(Modifier.fillMaxWidth())
                UpdatePhase.FAILED -> NoticeButton("RETRY DOWNLOAD") { ReleaseChecker.retry(context) }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                TextButton(onClick = {
                    try {
                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("$RELEASES/latest")))
                    } catch (e: Exception) {
                        android.widget.Toast.makeText(context, "Could not open GitHub.", android.widget.Toast.LENGTH_LONG).show()
                    }
                }) { Text("GitHub", color = DeltaTor.AccentLight) }
                TextButton(onClick = close) { Text(if (asset == null) "Close" else "Later", color = DeltaTor.Text) }
            }
        }
    }
}
