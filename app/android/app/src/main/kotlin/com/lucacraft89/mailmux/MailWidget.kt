package com.lucacraft89.mailmux

import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Typeface
import android.os.Build
import android.text.SpannableString
import android.text.format.DateFormat
import android.text.format.DateUtils
import android.text.style.StyleSpan
import android.view.View
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject

/**
 * The inbox on the home screen. Shows what the app last left here
 * (`home_widget_io.dart`), and has it look for more.
 */
class MailWidget : AppWidgetProvider() {
    /** When one is added, every half hour, after the phone starts and after an update. */
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        draw(context)
        MailWidgetJob.start(context)
    }

    override fun onDisabled(context: Context) {
        MailWidgetJob.stop(context)
        state(context).edit().clear().apply()
    }

    private class Channel(private val context: Context) : MethodChannel.MethodCallHandler {
        override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
            val manager = AppWidgetManager.getInstance(context)
            when (call.method) {
                "there" -> result.success(ids(context).isNotEmpty())
                "show" -> {
                    state(context).edit().putString(MAIL, call.arguments as String).apply()
                    draw(context)
                    result.success(null)
                }
                "can_add" -> result.success(Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && manager.isRequestPinAppWidgetSupported)
                "add" -> result.success(
                    Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && manager.requestPinAppWidget(name(context), null, null),
                )
                "opened" -> {
                    result.success(opened)
                    opened = null
                }
                else -> result.notImplemented()
            }
        }
    }

    companion object {
        private const val STATE = "mail_widget"
        const val MAIL = "mail"
        private const val OPEN = "com.lucacraft89.mailmux.WIDGET"
        private const val NOTICE = "notice"
        private const val WRITE = "write"

        /** What was tapped, as the payload of a notification, until the app takes it. */
        private var opened: String? = null

        fun state(context: Context) = context.getSharedPreferences(STATE, Context.MODE_PRIVATE)

        fun register(context: Context, messenger: BinaryMessenger) =
            MethodChannel(messenger, "mailmux/home_widget").also { it.setMethodCallHandler(Channel(context.applicationContext)) }

        private fun name(context: Context) = ComponentName(context, MailWidget::class.java)

        private fun ids(context: Context) = AppWidgetManager.getInstance(context).getAppWidgetIds(name(context))

        /** What was tapped, for a row of the list. */
        fun row(notice: String): Intent = Intent().putExtra(NOTICE, notice)

        /** Whether [intent] is from here. A mail is then in [opened]; a new message goes the way of other apps' ones. */
        fun take(intent: Intent?): Boolean {
            if (intent?.action != OPEN || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return false
            if (intent.getBooleanExtra(WRITE, false)) {
                OutsideActivity.waiting = OutsideActivity.Request(emptyMap()).also { it.files(emptyList()) }
            } else {
                opened = intent.getStringExtra(NOTICE) ?: "{}"
            }
            return true
        }

        private fun app(context: Context) = Intent(context, MainActivity::class.java).setAction(OPEN)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)

        /** Opens the app at [what] of `shortcuts.xml`. */
        fun shortcut(context: Context, what: String): Intent =
            if (what == WRITE) app(context).putExtra(WRITE, true) else app(context).putExtra(NOTICE, JSONObject(mapOf("show" to what)).toString())

        private fun open(context: Context, code: Int, flags: Int, more: Intent.() -> Unit = {}): PendingIntent =
            PendingIntent.getActivity(context, code, app(context).apply(more), flags or PendingIntent.FLAG_UPDATE_CURRENT)

        fun draw(context: Context) {
            val ids = ids(context)
            if (ids.isEmpty()) return
            val mail = state(context).getString(MAIL, null)
            val unread = mail?.takeIf { it.isNotEmpty() }?.let { runCatching { JSONObject(it).getInt("unread") }.getOrNull() } ?: 0
            val views = RemoteViews(context.packageName, R.layout.mail_widget)
            views.setTextViewText(R.id.widget_unread, if (unread > 999) "999+" else "$unread")
            views.setViewVisibility(R.id.widget_unread, if (unread > 0) View.VISIBLE else View.GONE)
            views.setTextViewText(
                R.id.widget_empty,
                context.getString(
                    when (mail) {
                        null -> R.string.widget_loading
                        "" -> R.string.widget_signed_out
                        else -> R.string.widget_empty
                    },
                ),
            )
            @Suppress("DEPRECATION")
            views.setRemoteAdapter(R.id.widget_list, Intent(context, MailWidgetRows::class.java))
            views.setEmptyView(R.id.widget_list, R.id.widget_empty)
            views.setOnClickPendingIntent(android.R.id.background, open(context, 1, PendingIntent.FLAG_IMMUTABLE))
            views.setOnClickPendingIntent(R.id.widget_write, open(context, 2, PendingIntent.FLAG_IMMUTABLE) { putExtra(WRITE, true) })
            // The rows fill in which mail.
            val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            views.setPendingIntentTemplate(R.id.widget_list, open(context, 3, mutable))
            val manager = AppWidgetManager.getInstance(context)
            manager.updateAppWidget(ids, views)
            @Suppress("DEPRECATION")
            manager.notifyAppWidgetViewDataChanged(ids, R.id.widget_list)
        }
    }
}

/** The conversations in the list. */
class MailWidgetRows : RemoteViewsService() {
    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory = Rows(applicationContext)

    private class Rows(private val context: Context) : RemoteViewsFactory {
        private var rows = JSONArray()

        override fun onCreate() {}

        override fun onDestroy() {}

        override fun onDataSetChanged() {
            val mail = MailWidget.state(context).getString(MailWidget.MAIL, null)
            rows = runCatching { JSONObject(mail!!).getJSONArray("rows") }.getOrDefault(JSONArray())
        }

        override fun getCount() = rows.length()

        override fun getViewAt(at: Int): RemoteViews? {
            val row = rows.optJSONObject(at) ?: return null
            val unread = row.optBoolean("unread")
            fun text(key: String): CharSequence {
                val t = row.optString(key)
                return if (unread) SpannableString(t).apply { setSpan(StyleSpan(Typeface.BOLD), 0, t.length, 0) } else t
            }
            return RemoteViews(context.packageName, R.layout.mail_widget_row).apply {
                setTextViewText(R.id.row_who, text("who"))
                setTextViewText(R.id.row_subject, text("subject"))
                setTextViewText(R.id.row_snippet, row.optString("snippet"))
                setTextViewText(R.id.row_date, date(row.optLong("date")))
                setImageViewBitmap(R.id.row_picture, picture(row))
                setOnClickFillInIntent(R.id.row, MailWidget.row(row.optString("notice")))
            }
        }

        private fun picture(row: JSONObject): Bitmap {
            val file = row.optString("picture").takeIf { it.isNotEmpty() }
            return NoticePictures.draw(
                file?.let(BitmapFactory::decodeFile),
                row.optString("letter"),
                row.optLong("background").toInt(),
                row.optLong("foreground").toInt(),
                128,
            )
        }

        private fun date(at: Long): String = when {
            at == 0L -> ""
            DateUtils.isToday(at) -> DateFormat.getTimeFormat(context).format(at)
            else -> DateUtils.formatDateTime(context, at, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_ALL)
        }

        override fun getLoadingView(): RemoteViews? = null

        override fun getViewTypeCount() = 1

        override fun getItemId(at: Int) = rows.optJSONObject(at)?.optString("id").hashCode().toLong()

        override fun hasStableIds() = true
    }
}

/** Has the app look what is in the inbox, again later if it cannot tell. */
class MailWidgetJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        thread {
            jobFinished(params, Headless.run(this, 60_000, "widget") != true)
        }
        return true
    }

    override fun onStopJob(params: JobParameters) = false

    companion object {
        private const val ID = 4711

        fun start(context: Context) {
            // Not only with a network: for Android that is one with internet
            // access, which a server at home does not need.
            val job = JobInfo.Builder(ID, ComponentName(context, MailWidgetJob::class.java))
                .setMinimumLatency(0)
                .setOverrideDeadline(5_000)
                .build()
            context.getSystemService(JobScheduler::class.java).schedule(job)
        }

        fun stop(context: Context) = context.getSystemService(JobScheduler::class.java).cancel(ID)
    }
}
