package io.github.lucacraft89.mailmux

import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var speech: Speech? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/sign_in").setMethodCallHandler { call, result ->
            if (call.method == "take") {
                result.success(SignInReturnActivity.address)
                SignInReturnActivity.address = null
            } else {
                result.notImplemented()
            }
        }
        speech = Speech(this).also { MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/speech").setMethodCallHandler(it) }
        // What the launcher calls an app, by its package name.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/apps").setMethodCallHandler { call, result ->
            if (call.method == "name") {
                val name = runCatching {
                    packageManager.getApplicationLabel(packageManager.getApplicationInfo(call.arguments as String, 0)).toString()
                }
                result.success(name.getOrNull())
            } else {
                result.notImplemented()
            }
        }
    }

    override fun onDestroy() {
        speech?.close()
        super.onDestroy()
    }
}
