package io.github.lucacraft89.mailmux

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.util.Locale

/** Reads text aloud with a voice that is on the device. */
class Speech(private val context: Context) : MethodChannel.MethodCallHandler {
    private val main = Handler(Looper.getMainLooper())
    private var engine: TextToSpeech? = null
    private var ready = false
    private var waiting: (() -> Unit)? = null
    private var pending: MethodChannel.Result? = null
    private var count = 0

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "speak" -> {
                finish(true)
                pending = result
                val text = call.argument<String>("text").orEmpty()
                val language = call.argument<String>("language").orEmpty()
                withEngine { say(text, language) }
            }
            "stop" -> {
                waiting = null
                engine?.stop()
                finish(true)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    fun close() {
        waiting = null
        engine?.shutdown()
        engine = null
        ready = false
        pending = null
    }

    private fun withEngine(then: () -> Unit) {
        if (ready) return then()
        waiting = then
        if (engine != null) return
        engine = TextToSpeech(context.applicationContext) { status ->
            main.post {
                if (status == TextToSpeech.SUCCESS) {
                    ready = true
                    engine?.setOnUtteranceProgressListener(listener)
                    waiting?.invoke()
                } else {
                    engine = null
                    finish(false)
                }
                waiting = null
            }
        }
    }

    private fun say(text: String, language: String) {
        val tts = engine ?: return finish(false)
        // Voices on the network would send the mail away.
        val own = runCatching { tts.voices }.getOrNull().orEmpty().filter {
            !it.isNetworkConnectionRequired &&
                TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED !in it.features.orEmpty()
        }
        val fits = own.filter { it.locale.language == Locale(language).language }
        val usual = runCatching { tts.defaultVoice }.getOrNull()
        val country = Locale.getDefault().country
        val voice = fits.find { it == usual }
            ?: fits.sortedByDescending { it.quality }.let { all -> all.find { it.locale.country == country } ?: all.firstOrNull() }
            ?: own.find { it == usual }
            ?: return finish(false)
        tts.voice = voice
        val id = (++count).toString()
        if (tts.speak(text, TextToSpeech.QUEUE_FLUSH, null, id) != TextToSpeech.SUCCESS) finish(false)
    }

    private val listener = object : UtteranceProgressListener() {
        override fun onStart(id: String?) {}
        override fun onDone(id: String?) = ended(id, true)
        @Deprecated("Replaced by the one with a code")
        override fun onError(id: String?) = ended(id, false)
        override fun onError(id: String?, code: Int) = ended(id, false)
    }

    private fun ended(id: String?, ok: Boolean) {
        main.post { if (id == count.toString()) finish(ok) }
    }

    private fun finish(ok: Boolean) {
        val result = pending ?: return
        pending = null
        if (ok) result.success(null) else result.error("no_voice", null, null)
    }
}
