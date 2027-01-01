package com.lucacraft89.mailmux

import android.app.Activity
import android.print.PrintAttributes
import android.print.PrintManager
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/** Hands a message to Android's print window, which can also save it as a PDF. */
class MailPrint(private val activity: Activity) : MethodChannel.MethodCallHandler {
    /** Android reads the page from here for as long as its window is open. */
    private var page: WebView? = null

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        if (call.method != "print") return result.notImplemented()
        val document = call.argument<String>("document").orEmpty()
        val name = call.argument<String>("name").orEmpty()
        close()
        // There is no web view while the system updates it.
        val view = runCatching { WebView(activity) }.getOrElse { return result.success(false) }
        page = view
        view.settings.apply {
            javaScriptEnabled = false
            blockNetworkLoads = true
            allowFileAccess = false
            allowContentAccess = false
        }
        var asked = false
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

            override fun onPageFinished(view: WebView, url: String?) {
                if (asked) return
                asked = true
                val started = runCatching {
                    activity.getSystemService(PrintManager::class.java)
                        .print(name, view.createPrintDocumentAdapter(name), PrintAttributes.Builder().build())
                }
                result.success(started.isSuccess)
            }

            /** Unhandled, a crash of the page's own process ends the whole app. */
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (view === page) close()
                if (!asked) {
                    asked = true
                    result.success(false)
                }
                return true
            }
        }
        view.loadDataWithBaseURL(null, document, "text/html", "utf-8", null)
    }

    fun close() {
        page?.destroy()
        page = null
    }
}
