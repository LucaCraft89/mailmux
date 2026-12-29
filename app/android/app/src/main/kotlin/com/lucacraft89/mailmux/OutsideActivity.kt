package com.lucacraft89.mailmux

import android.app.Activity
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import java.io.File
import java.util.UUID
import kotlin.concurrent.thread

/**
 * Where other apps bring mail to write: an email address that was tapped, or
 * something that was shared. Keeps it for the app and brings that to the front
 * as the launcher does, so there is only one of it.
 */
class OutsideActivity : Activity() {
    private class Open(val name: String, val type: String, val from: ParcelFileDescriptor?)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Started again after it was put away: that one is done.
        if (savedInstanceState != null) return finish()
        val sent = intent ?: return finish()
        val uris = if (sent.action == Intent.ACTION_SEND || sent.action == Intent.ACTION_SEND_MULTIPLE) shared(sent) else emptyList()
        val request = Request(
            mapOf(
                "mailto" to sent.dataString?.takeIf { sent.data?.scheme?.lowercase() == "mailto" },
                "to" to list(sent, Intent.EXTRA_EMAIL),
                "cc" to list(sent, Intent.EXTRA_CC),
                "bcc" to list(sent, Intent.EXTRA_BCC),
                "subject" to sent.getStringExtra(Intent.EXTRA_SUBJECT),
                "text" to sent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString(),
            ),
        )
        waiting = request
        packageManager.getLaunchIntentForPackage(packageName)
            ?.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            ?.let(::startActivity)
        val cache = File(cacheDir, FOLDER)
        thread {
            // The files are ours to open only as long as this activity is there;
            // what is open can be read afterwards too.
            val open = uris.map { open(it, sent.type) }
            runOnUiThread(::finish)
            // What an earlier one left.
            cache.listFiles()?.filter { it.lastModified() < System.currentTimeMillis() - DAY }?.forEach { it.delete() }
            cache.mkdirs()
            request.files(open.map { copy(it, cache) })
        }
    }

    private fun list(sent: Intent, key: String) = sent.getStringArrayExtra(key)?.toList() ?: emptyList()

    private fun shared(sent: Intent): List<Uri> {
        @Suppress("DEPRECATION")
        val all: List<Uri?> = runCatching {
            if (sent.action == Intent.ACTION_SEND_MULTIPLE) {
                sent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            } else {
                listOf(sent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
            }
        }.getOrDefault(emptyList())
        return all.filterNotNull().filter(::foreign).take(MAX_FILES)
    }

    /**
     * Only what another app offers. A path, or our own provider, would have
     * Mailmux attach files of its own that the other app cannot read.
     */
    private fun foreign(uri: Uri): Boolean {
        if (uri.scheme != ContentResolver.SCHEME_CONTENT) return false
        val authority = uri.authority?.substringAfterLast('@') ?: return false
        return packageManager.resolveContentProvider(authority, 0)?.packageName != packageName
    }

    private fun open(uri: Uri, type: String?): Open {
        var name = uri.lastPathSegment?.substringAfterLast('/').orEmpty()
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0)?.let { n -> name = n }
            }
        }
        val kind = runCatching { contentResolver.getType(uri) }.getOrNull() ?: type?.takeIf { !it.contains('*') }
        return Open(name, kind ?: "application/octet-stream", runCatching { contentResolver.openFileDescriptor(uri, "r") }.getOrNull())
    }

    /** `path` null: could not be read. A file over the limit is cut there, which tells the app that it is too large. */
    private fun copy(file: Open, cache: File): Map<String, String?> {
        val to = File(cache, UUID.randomUUID().toString())
        val done = file.from != null && runCatching {
            ParcelFileDescriptor.AutoCloseInputStream(file.from).use { input ->
                to.outputStream().use { output ->
                    val buffer = ByteArray(1 shl 16)
                    var left = MAX_BYTES + 1
                    while (left > 0) {
                        val n = input.read(buffer, 0, minOf(left, buffer.size.toLong()).toInt())
                        if (n < 0) break
                        output.write(buffer, 0, n)
                        left -= n
                    }
                }
            }
        }.isSuccess
        if (!done) to.delete()
        return mapOf("name" to file.name, "type" to file.type, "path" to if (done) to.path else null)
    }

    /** What to write, and the files once they are copied. Used on the main thread. */
    class Request(private val head: Map<String, Any?>) {
        private var files: List<Map<String, String?>>? = null
        private var then: ((Map<String, Any?>) -> Unit)? = null

        fun files(all: List<Map<String, String?>>) {
            Handler(Looper.getMainLooper()).post {
                files = all
                then?.invoke(head + ("files" to all))
            }
        }

        fun whenReady(f: (Map<String, Any?>) -> Unit) {
            files?.let { f(head + ("files" to it)) } ?: run { then = f }
        }
    }

    companion object {
        private const val FOLDER = "shared"
        private const val MAX_FILES = 50
        private const val MAX_BYTES = 25L * 1024 * 1024
        private const val DAY = 24L * 3600 * 1000

        var waiting: Request? = null
    }
}
