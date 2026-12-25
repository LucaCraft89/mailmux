package io.github.lucacraft89.mailmux

import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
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
    }
}
