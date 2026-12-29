package com.lucacraft89.mailmux

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import io.flutter.FlutterInjector
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor.DartEntrypoint
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** The app without a window (`connectionMain` in push_android.dart). */
object Headless {
    /** Runs it for one thing, for so long at most. Null: that failed. Not on the main thread. */
    fun run(context: Context, forMs: Long, vararg what: String): Any? {
        val main = Handler(Looper.getMainLooper())
        val done = CountDownLatch(1)
        var answer: Any? = null
        var engine: FlutterEngine? = null
        main.post {
            runCatching {
                val e = FlutterEngine(context).also { engine = it }
                NoticePictures.register(e.dartExecutor.binaryMessenger)
                MailWidget.register(context, e.dartExecutor.binaryMessenger)
                MethodChannel(e.dartExecutor.binaryMessenger, "mailmux/connection_app").setMethodCallHandler { call, result ->
                    answer = call.arguments
                    result.success(null)
                    done.countDown()
                }
                e.dartExecutor.executeDartEntrypoint(
                    DartEntrypoint(FlutterInjector.instance().flutterLoader().findAppBundlePath(), "package:mailmux/core/push/push_android.dart", "connectionMain"),
                    what.toList(),
                )
            }.onFailure {
                Log.w("Mailmux", "the app does not start", it)
                done.countDown()
            }
        }
        done.await(forMs, TimeUnit.MILLISECONDS)
        main.post { engine?.destroy() }
        return answer
    }
}
