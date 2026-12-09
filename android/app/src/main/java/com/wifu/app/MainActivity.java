package com.wifu.app;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.AssetFileDescriptor;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.util.Log;
import android.view.View;
import android.view.WindowManager;
import android.webkit.ConsoleMessage;
import android.webkit.PermissionRequest;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.webkit.JavascriptInterface;
import android.widget.ProgressBar;
import android.widget.TextView;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

public class MainActivity extends Activity {
    private static final String TAG = "Wifu";
    private static final String ASSET_VERSION = "2";
    private static final int REQ_MIC = 1001;
    private static final String[] MODEL_ASSETS = {
            "models/amy.onnx",
            "models/amy.onnx.json",
            "models/ggml-tiny-q5_1.bin"
    };
    private static final String ESPEAK_ZIP = "espeak-ng-data.zip";

    static {
        System.loadLibrary("wifu_backend");
    }

    private WebView webView;
    private View splash;
    private TextView splashStatus;
    private ProgressBar splashProgress;
    private PermissionRequest pendingPermission;
    private boolean pageLoaded;
    private boolean splashHidden;
    private static String processToken;
    private TextToSpeech systemTts;
    private boolean systemTtsReady;
    private String pendingTtsText;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        getWindow().addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        getWindow().setStatusBarColor(Color.parseColor("#0a0a12"));
        getWindow().setNavigationBarColor(Color.parseColor("#0a0a12"));

        setContentView(R.layout.activity_main);

        webView = findViewById(R.id.webview);
        splash = findViewById(R.id.splash);
        splashStatus = findViewById(R.id.splashStatus);
        splashProgress = findViewById(R.id.splashProgress);

        initializeSystemTts();
        configureWebView();
        prepareAndStart();
    }

    private void initializeSystemTts() {
        systemTts = new TextToSpeech(this, status -> {
            if (status != TextToSpeech.SUCCESS || systemTts == null) {
                Log.w(TAG, "Android system TTS is unavailable");
                return;
            }
            int language = systemTts.setLanguage(Locale.getDefault());
            if (language == TextToSpeech.LANG_MISSING_DATA
                    || language == TextToSpeech.LANG_NOT_SUPPORTED) {
                systemTts.setLanguage(Locale.US);
            }
            systemTts.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                @Override
                public void onStart(String utteranceId) { }

                @Override
                public void onDone(String utteranceId) {
                    runOnUiThread(() -> {
                        if (webView != null) {
                            webView.evaluateJavascript(
                                    "window.wifuNativeSpeechDone && window.wifuNativeSpeechDone()",
                                    null
                            );
                        }
                    });
                }

                @Override
                public void onError(String utteranceId) {
                    onDone(utteranceId);
                }
            });
            systemTtsReady = true;
            if (pendingTtsText != null) {
                String pending = pendingTtsText;
                pendingTtsText = null;
                speakWithSystemTts(pending);
            }
        });
    }

    private void speakWithSystemTts(String text) {
        if (systemTts == null || !systemTtsReady) {
            pendingTtsText = text;
            return;
        }
        Locale speechLocale = text.matches("(?s).*[\\u0980-\\u09FF].*")
                ? Locale.forLanguageTag("bn-BD")
                : Locale.getDefault();
        int language = systemTts.setLanguage(speechLocale);
        if (language == TextToSpeech.LANG_MISSING_DATA
                || language == TextToSpeech.LANG_NOT_SUPPORTED) {
            systemTts.setLanguage(Locale.US);
        }
        int result = systemTts.speak(
                text,
                TextToSpeech.QUEUE_FLUSH,
                null,
                "wifu-" + System.currentTimeMillis()
        );
        if (result == TextToSpeech.ERROR) {
            Log.w(TAG, "Android system TTS failed to speak");
        }
    }

    private final class NativeVoice {
        @JavascriptInterface
        public void speak(String text) {
            if (text == null || text.trim().isEmpty() || text.length() > 1500) {
                return;
            }
            main.post(() -> speakWithSystemTts(text));
        }

        @JavascriptInterface
        public void stop() {
            main.post(() -> {
                if (systemTts != null) {
                    systemTts.stop();
                }
            });
        }
    }

    private void configureWebView() {
        webView.setBackgroundColor(Color.parseColor("#0a0a12"));
        webView.addJavascriptInterface(new NativeVoice(), "WifuNativeVoice");

        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setDatabaseEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setCacheMode(WebSettings.LOAD_DEFAULT);
        settings.setSupportZoom(false);
        settings.setBuiltInZoomControls(false);
        settings.setDisplayZoomControls(false);
        settings.setUseWideViewPort(true);
        settings.setLoadWithOverviewMode(true);
        settings.setSafeBrowsingEnabled(false);

        if ((getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0) {
            WebView.setWebContentsDebuggingEnabled(true);
        }

        webView.setOverScrollMode(View.OVER_SCROLL_NEVER);
        webView.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri uri = request.getUrl();
                String host = uri.getHost();
                if ("127.0.0.1".equals(host) || "localhost".equals(host)) {
                    return false;
                }
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, uri));
                } catch (Exception ignored) {
                    // Nothing can open this link; keep the app on screen.
                }
                return true;
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                pageLoaded = true;
                hideSplash();
            }

            @Override
            public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                if (request.isForMainFrame() && !pageLoaded) {
                    showError(getString(R.string.startup_error));
                }
            }
        });

        webView.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onPermissionRequest(final PermissionRequest request) {
                handlePermissionRequest(request);
            }

            @Override
            public boolean onConsoleMessage(ConsoleMessage message) {
                Log.d(TAG, message.message() + " (" + message.lineNumber() + ")");
                return true;
            }
        });
    }

    private void prepareAndStart() {
        worker.execute(() -> {
            try {
                File files = getFilesDir();
                File marker = new File(files, ".wifu-assets-" + ASSET_VERSION);
                if (!marker.isFile() || !assetsReady(files)) {
                    if (marker.exists() && !marker.delete()) {
                        throw new IOException("Could not reset incomplete voice data.");
                    }
                    prepareAssets(files);
                    writeMarker(marker);
                }

                String token = processToken();
                int port = WifuBridge.start(files.getAbsolutePath(), token);
                if (port <= 0) {
                    throw new IOException("The local server did not start.");
                }

                String url = "http://127.0.0.1:" + port + "/?k=" + token;
                main.post(() -> {
                    webView.loadUrl(url);
                    main.postDelayed(this::hideSplash, 5000);
                });
            } catch (Throwable error) {
                Log.e(TAG, "startup failed", error);
                String message = error.getMessage();
                if (message == null || message.isEmpty()) {
                    message = getString(R.string.startup_error);
                }
                final String text = message;
                main.post(() -> showError(text));
            }
        });
    }

    private boolean assetsReady(File files) {
        for (String name : MODEL_ASSETS) {
            File model = new File(files, name);
            if (!model.isFile() || model.length() <= 0) {
                return false;
            }
        }

        File data = new File(files, "espeak-ng-data");
        String[] required = {"phontab", "phondata", "phonindex", "intonations", "en_dict"};
        for (String name : required) {
            File file = new File(data, name);
            if (!file.isFile() || file.length() <= 0) {
                return false;
            }
        }
        File voiceVariants = new File(data, "voices/!v");
        String[] variants = voiceVariants.list();
        return new File(data, "lang").isDirectory()
                && variants != null
                && variants.length > 0;
    }

    private void prepareAssets(File files) throws IOException {
        File models = new File(files, "models");
        if (!models.isDirectory() && !models.mkdirs()) {
            throw new IOException("Could not create the model folder.");
        }

        long total = 0;
        for (String name : MODEL_ASSETS) {
            long length = assetLength(name);
            if (length > 0) {
                total += length;
            }
        }
        long zipLength = assetLength(ESPEAK_ZIP);
        if (zipLength > 0) {
            total += zipLength;
        }

        final Progress progress = new Progress(total);
        publishProgress(0, "Preparing voice models…");

        long copied = 0;
        for (String name : MODEL_ASSETS) {
            File target = new File(files, name);
            copied += copyAsset(name, target, progress, copied);
        }

        publishProgress(progress.percent(copied), "Unpacking voice data…");
        unzipAsset(ESPEAK_ZIP, files, progress, copied, zipLength);

        publishProgress(100, "Starting…");

        for (String name : MODEL_ASSETS) {
            File model = new File(files, name);
            if (!model.isFile() || model.length() <= 0) {
                throw new IOException("A voice model is missing or empty: " + name);
            }
        }
        File data = new File(files, "espeak-ng-data");
        for (String name : new String[]{"phontab", "phondata", "phonindex", "intonations", "en_dict"}) {
            File file = new File(data, name);
            if (!file.isFile() || file.length() <= 0) {
                throw new IOException("Compiled voice data is missing: " + name);
            }
        }
        File voiceVariants = new File(data, "voices/!v");
        String[] variants = voiceVariants.list();
        if (!new File(data, "lang").isDirectory()
                || variants == null
                || variants.length == 0) {
            throw new IOException("The language and voice definitions are incomplete.");
        }
    }

    private long copyAsset(String name, File target, Progress progress, long base) throws IOException {
        File parent = target.getParentFile();
        if (parent != null && !parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Could not create " + parent.getName());
        }

        File temp = new File(target.getPath() + ".part");
        long written = 0;
        byte[] buffer = new byte[1024 * 1024];

        try (InputStream input = getAssets().open(name);
             OutputStream output = new FileOutputStream(temp)) {
            int read;
            while ((read = input.read(buffer)) != -1) {
                output.write(buffer, 0, read);
                written += read;
                progress.done = base + written;
                publishProgress(progress.percent(progress.done), "Preparing voice models…");
            }
            output.flush();
        }

        if (target.exists() && !target.delete()) {
            throw new IOException("Could not replace " + target.getName());
        }
        if (!temp.renameTo(target)) {
            throw new IOException("Could not finish " + target.getName());
        }
        return written;
    }

    private void unzipAsset(String name, File root, Progress progress, long base, long zipLength) throws IOException {
        int entries = countZipEntries(name);
        if (entries <= 0) {
            entries = 1;
        }
        long perEntry = Math.max(1, zipLength / entries);
        int index = 0;
        String rootPath = root.getCanonicalPath() + File.separator;

        try (ZipInputStream zip = new ZipInputStream(getAssets().open(name))) {
            ZipEntry entry;
            byte[] buffer = new byte[256 * 1024];
            while ((entry = zip.getNextEntry()) != null) {
                File target = new File(root, entry.getName());
                String targetPath = target.getCanonicalPath();
                if (!targetPath.startsWith(rootPath)) {
                    throw new IOException("Invalid voice data entry.");
                }

                if (entry.isDirectory()) {
                    if (!target.isDirectory() && !target.mkdirs()) {
                        throw new IOException("Could not create the voice data folder.");
                    }
                } else {
                    File parent = target.getParentFile();
                    if (parent != null && !parent.isDirectory() && !parent.mkdirs()) {
                        throw new IOException("Could not create the voice data folder.");
                    }
                    try (OutputStream output = new FileOutputStream(target)) {
                        int read;
                        while ((read = zip.read(buffer)) != -1) {
                            output.write(buffer, 0, read);
                        }
                        output.flush();
                    }
                    index++;
                    progress.done = base + Math.min(zipLength, perEntry * index);
                    publishProgress(progress.percent(progress.done), "Unpacking voice data…");
                }
                zip.closeEntry();
            }
        }
    }

    private int countZipEntries(String name) {
        int count = 0;
        try (ZipInputStream zip = new ZipInputStream(getAssets().open(name))) {
            ZipEntry entry;
            while ((entry = zip.getNextEntry()) != null) {
                if (!entry.isDirectory()) {
                    count++;
                }
                zip.closeEntry();
            }
        } catch (IOException ignored) {
            return 0;
        }
        return count;
    }

    private long assetLength(String name) {
        try (AssetFileDescriptor descriptor = getAssets().openFd(name)) {
            return descriptor.getLength();
        } catch (IOException ignored) {
            // Compressed assets cannot be opened as a file descriptor.
        }
        try (InputStream input = getAssets().open(name)) {
            return input.available();
        } catch (IOException ignored) {
            return -1;
        }
    }

    private void writeMarker(File marker) throws IOException {
        try (OutputStream output = new FileOutputStream(marker)) {
            output.write(ASSET_VERSION.getBytes(StandardCharsets.UTF_8));
        }
    }

    private void publishProgress(int percent, String message) {
        main.post(() -> {
            if (splashHidden) {
                return;
            }
            splashStatus.setText(message);
            if (percent < 0) {
                splashProgress.setIndeterminate(true);
            } else {
                if (splashProgress.isIndeterminate()) {
                    splashProgress.setIndeterminate(false);
                }
                splashProgress.setProgress(Math.max(0, Math.min(100, percent)));
            }
        });
    }

    private void hideSplash() {
        if (splashHidden) {
            return;
        }
        splashHidden = true;
        splash.animate()
                .alpha(0f)
                .setDuration(280)
                .withEndAction(() -> splash.setVisibility(View.GONE))
                .start();
    }

    private void showError(String message) {
        splashHidden = false;
        splash.setVisibility(View.VISIBLE);
        splash.setAlpha(1f);
        splashProgress.setVisibility(View.GONE);
        splashStatus.setText(message);
    }

    private void handlePermissionRequest(PermissionRequest request) {
        boolean wantsAudio = false;
        for (String resource : request.getResources()) {
            if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(resource)) {
                wantsAudio = true;
                break;
            }
        }
        if (!wantsAudio) {
            request.deny();
            return;
        }

        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            request.grant(request.getResources());
        } else {
            pendingPermission = request;
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_MIC);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode != REQ_MIC) {
            return;
        }
        PermissionRequest request = pendingPermission;
        pendingPermission = null;
        if (request == null) {
            return;
        }
        if (grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            request.grant(request.getResources());
        } else {
            request.deny();
        }
    }

    @Override
    protected void onPause() {
        if (webView != null) {
            webView.evaluateJavascript("window.wifuPauseAudio&&window.wifuPauseAudio()", null);
            webView.onPause();
        }
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (webView != null) {
            webView.onResume();
        }
    }

    @Override
    public void onBackPressed() {
        if (webView == null || !pageLoaded) {
            super.onBackPressed();
            return;
        }
        webView.evaluateJavascript("(window.wifuBack&&window.wifuBack())?1:0", value -> {
            if (!"1".equals(value)) {
                finish();
            }
        });
    }

    @Override
    protected void onDestroy() {
        if (webView != null) {
            webView.loadUrl("about:blank");
            webView.destroy();
            webView = null;
        }
        worker.shutdownNow();
        if (systemTts != null) {
            systemTts.stop();
            systemTts.shutdown();
            systemTts = null;
        }
        super.onDestroy();
    }

    private static synchronized String processToken() {
        if (processToken == null) {
            processToken = randomToken();
        }
        return processToken;
    }

    private static String randomToken() {
        byte[] bytes = new byte[16];
        new SecureRandom().nextBytes(bytes);
        StringBuilder builder = new StringBuilder(bytes.length * 2);
        for (byte value : bytes) {
            builder.append(String.format(Locale.US, "%02x", value & 0xff));
        }
        return builder.toString();
    }

    private static final class Progress {
        final long total;
        long done;

        Progress(long total) {
            this.total = total;
        }

        int percent(long value) {
            if (total <= 0) {
                return -1;
            }
            return (int) Math.min(100, Math.max(0, value * 100 / total));
        }
    }
}
