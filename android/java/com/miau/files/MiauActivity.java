package com.miau.files;

import android.Manifest;
import android.app.AlertDialog;
import android.app.NativeActivity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothServerSocket;
import android.bluetooth.BluetoothSocket;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.PowerManager;
import android.os.storage.StorageManager;
import android.os.storage.StorageVolume;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.text.InputType;
import android.util.Log;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.Toast;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Set;
import java.util.UUID;

/**
 * Capa Java mínima de MiauFiles. Todo lo de la app está en Rust (libmiaufiles.so);
 * aquí sólo va lo que Android exige desde Java: diálogos con teclado, permisos,
 * recibir archivos compartidos, abrir/compartir con otras apps y Bluetooth RFCOMM.
 */
public class MiauActivity extends NativeActivity {
    static {
        System.loadLibrary("miaufiles");
    }

    private static final String TAG = "MiauFiles";
    private static final UUID BT_UUID = UUID.fromString("6f2b3c9e-4a51-4f1e-9d33-5b8a7c1e2f60");

    private native void nativeWake();

    private final ArrayDeque<String> prompts = new ArrayDeque<>();
    private final ArrayList<String> incoming = new ArrayList<>();
    private volatile boolean incomingBusy = false;

    private void wake() {
        try {
            nativeWake();
        } catch (Throwable t) {
            // La biblioteca aún no termina de cargar.
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        setupEdgeToEdge();
        new Thread(this::cleanIncoming, "miau-clean").start();
        handleIntent(getIntent());
    }

    // ------------------------------------------------------------------ barras del sistema

    private volatile int inTop, inBottom, inLeft, inRight;

    /**
     * La app siempre dibuja detrás de las barras de estado y navegación (así se comporta igual en
     * todos los Android) y Rust deja libres estos márgenes para no quedar debajo de los botones.
     */
    private void setupEdgeToEdge() {
        android.view.Window w = getWindow();
        View decor = w.getDecorView();
        if (Build.VERSION.SDK_INT >= 30) {
            w.setDecorFitsSystemWindows(false);
        } else {
            decor.setSystemUiVisibility(decor.getSystemUiVisibility()
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
        if (Build.VERSION.SDK_INT >= 29) {
            w.setNavigationBarContrastEnforced(false);
            w.setStatusBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams lp = w.getAttributes();
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            w.setAttributes(lp);
        }
        decor.setOnApplyWindowInsetsListener((v, ins) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets i = ins.getInsets(android.view.WindowInsets.Type.systemBars() | android.view.WindowInsets.Type.displayCutout());
                inTop = i.top; inBottom = i.bottom; inLeft = i.left; inRight = i.right;
            } else {
                inTop = ins.getSystemWindowInsetTop(); inBottom = ins.getSystemWindowInsetBottom();
                inLeft = ins.getSystemWindowInsetLeft(); inRight = ins.getSystemWindowInsetRight();
            }
            wake();
            return v.onApplyWindowInsets(ins);
        });
        decor.requestApplyInsets();
    }

    public String insets() {
        return inTop + "," + inBottom + "," + inLeft + "," + inRight;
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleIntent(intent);
    }

    // ------------------------------------------------------------------ diálogos de texto

    public void promptText(final int id, final String title, final String initial, final String hint, final boolean password) {
        runOnUiThread(() -> {
            final EditText et = new EditText(this);
            et.setSingleLine(true);
            et.setText(initial);
            et.setHint(hint);
            if (password) {
                et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            } else {
                et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            }
            et.setImeOptions(EditorInfo.IME_ACTION_DONE);
            // Selecciona el nombre sin la extensión (como en los exploradores de escritorio).
            int dot = initial.lastIndexOf('.');
            if (dot > 0) et.setSelection(0, dot); else et.setSelection(initial.length());
            FrameLayout box = new FrameLayout(this);
            int pad = (int) (20 * getResources().getDisplayMetrics().density);
            box.setPadding(pad, pad / 2, pad, 0);
            box.addView(et);
            final boolean[] answered = {false};
            final AlertDialog d = new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                    .setTitle(title)
                    .setView(box)
                    .setPositiveButton("Aceptar", (dd, w) -> {
                        answered[0] = true;
                        pushPrompt(id + "\n1\n" + et.getText().toString());
                    })
                    .setNegativeButton("Cancelar", (dd, w) -> {
                        answered[0] = true;
                        pushPrompt(id + "\n0\n");
                    })
                    .create();
            d.setOnDismissListener(dd -> {
                if (!answered[0]) pushPrompt(id + "\n0\n");
            });
            et.setOnEditorActionListener((v, actionId, ev) -> {
                if (actionId == EditorInfo.IME_ACTION_DONE || (ev != null && ev.getKeyCode() == KeyEvent.KEYCODE_ENTER)) {
                    answered[0] = true;
                    pushPrompt(id + "\n1\n" + et.getText().toString());
                    d.dismiss();
                    return true;
                }
                return false;
            });
            if (d.getWindow() != null) {
                d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            }
            d.show();
            et.requestFocus();
        });
    }

    private synchronized void pushPrompt(String s) {
        prompts.add(s);
        wake();
    }

    public synchronized String takePrompt() {
        return prompts.poll();
    }

    public void toast(final String msg) {
        runOnUiThread(() -> Toast.makeText(this, msg, Toast.LENGTH_SHORT).show());
    }

    // ------------------------------------------------------------------ almacenamiento

    public String storageRoots() {
        StringBuilder sb = new StringBuilder();
        try {
            if (Build.VERSION.SDK_INT >= 30) {
                StorageManager sm = (StorageManager) getSystemService(Context.STORAGE_SERVICE);
                for (StorageVolume v : sm.getStorageVolumes()) {
                    File d = v.getDirectory();
                    if (d == null || !Environment.MEDIA_MOUNTED.equals(v.getState())) continue;
                    String label = v.isPrimary() ? "Almacenamiento interno" : v.getDescription(this);
                    String kind = "internal";
                    if (!v.isPrimary()) {
                        String low = (label == null ? "" : label).toLowerCase();
                        kind = (low.contains("usb") || low.contains("otg")) ? "usb" : "sd";
                    }
                    sb.append(kind).append('\t').append(label).append('\t').append(d.getAbsolutePath()).append('\n');
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "storageRoots", t);
        }
        if (sb.length() == 0) {
            sb.append("internal\tAlmacenamiento interno\t").append(Environment.getExternalStorageDirectory().getAbsolutePath()).append('\n');
            File[] dirs = getExternalFilesDirs(null);
            for (int i = 1; dirs != null && i < dirs.length; i++) {
                if (dirs[i] == null) continue;
                String p = dirs[i].getAbsolutePath();
                int cut = p.indexOf("/Android/");
                if (cut > 0) sb.append("sd\tTarjeta SD\t").append(p, 0, cut).append('\n');
            }
        }
        return sb.toString();
    }

    // ------------------------------------------------------------------ miniaturas

    /**
     * Miniatura de un archivo: kind 0 = imagen, 1 = video, 2 = APK (su ícono), 3 = PDF (primera página).
     * Devuelve ancho y alto (4 bytes cada uno) seguidos de los píxeles RGBA premultiplicados, o null.
     */
    public byte[] thumbnail(String path, int kind, int size) {
        android.graphics.Bitmap b = null;
        try {
            File f = new File(path);
            android.util.Size sz = new android.util.Size(size, size);
            switch (kind) {
                case 0:
                    if (Build.VERSION.SDK_INT >= 29) b = android.media.ThumbnailUtils.createImageThumbnail(f, sz, null);
                    else {
                        android.graphics.BitmapFactory.Options o = new android.graphics.BitmapFactory.Options();
                        o.inJustDecodeBounds = true;
                        android.graphics.BitmapFactory.decodeFile(path, o);
                        int s = 1;
                        while (Math.max(o.outWidth, o.outHeight) / (s * 2) >= size) s *= 2;
                        o = new android.graphics.BitmapFactory.Options();
                        o.inSampleSize = s;
                        b = android.graphics.BitmapFactory.decodeFile(path, o);
                    }
                    break;
                case 1:
                    if (Build.VERSION.SDK_INT >= 29) b = android.media.ThumbnailUtils.createVideoThumbnail(f, sz, null);
                    else b = android.media.ThumbnailUtils.createVideoThumbnail(path, android.provider.MediaStore.Images.Thumbnails.MINI_KIND);
                    break;
                case 2: {
                    PackageManager pm = getPackageManager();
                    android.content.pm.PackageInfo pi = pm.getPackageArchiveInfo(path, 0);
                    if (pi != null && pi.applicationInfo != null) {
                        pi.applicationInfo.sourceDir = path;
                        pi.applicationInfo.publicSourceDir = path;
                        android.graphics.drawable.Drawable d = pi.applicationInfo.loadIcon(pm);
                        b = android.graphics.Bitmap.createBitmap(size, size, android.graphics.Bitmap.Config.ARGB_8888);
                        android.graphics.Canvas c = new android.graphics.Canvas(b);
                        d.setBounds(0, 0, size, size);
                        d.draw(c);
                    }
                    break;
                }
                case 3: {
                    try (android.os.ParcelFileDescriptor pfd = android.os.ParcelFileDescriptor.open(f, android.os.ParcelFileDescriptor.MODE_READ_ONLY);
                         android.graphics.pdf.PdfRenderer r = new android.graphics.pdf.PdfRenderer(pfd)) {
                        if (r.getPageCount() > 0) {
                            android.graphics.pdf.PdfRenderer.Page pg = r.openPage(0);
                            float k = (float) size / Math.max(pg.getWidth(), pg.getHeight());
                            int w = Math.max(1, Math.round(pg.getWidth() * k)), h = Math.max(1, Math.round(pg.getHeight() * k));
                            b = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888);
                            b.eraseColor(android.graphics.Color.WHITE);
                            pg.render(b, null, null, android.graphics.pdf.PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY);
                            pg.close();
                        }
                    }
                    break;
                }
            }
            if (b == null) return null;
            if (b.getConfig() != android.graphics.Bitmap.Config.ARGB_8888) {
                android.graphics.Bitmap c = b.copy(android.graphics.Bitmap.Config.ARGB_8888, false);
                b.recycle();
                b = c;
            }
            int m = Math.max(b.getWidth(), b.getHeight());
            if (m > size * 1.4f) {
                float k = (float) size / m;
                android.graphics.Bitmap c = android.graphics.Bitmap.createScaledBitmap(b, Math.max(1, Math.round(b.getWidth() * k)), Math.max(1, Math.round(b.getHeight() * k)), true);
                if (c != b) b.recycle();
                b = c;
            }
            int w = b.getWidth(), h = b.getHeight();
            java.nio.ByteBuffer buf = java.nio.ByteBuffer.allocate(8 + w * h * 4);
            buf.putInt(w);
            buf.putInt(h);
            b.copyPixelsToBuffer(buf);
            return buf.array();
        } catch (Throwable t) {
            return null;
        } finally {
            // Los píxeles viven en memoria nativa: sin esto se acumulan hasta que pase el recolector.
            if (b != null) b.recycle();
        }
    }

    /** Vibración corta al mantener presionado. */
    public void haptic(final int kind) {
        runOnUiThread(() -> {
            try {
                getWindow().getDecorView().performHapticFeedback(kind == 1
                        ? android.view.HapticFeedbackConstants.KEYBOARD_TAP
                        : android.view.HapticFeedbackConstants.LONG_PRESS);
            } catch (Throwable ignored) {
            }
        });
    }

    public boolean isNightMode() {
        int m = getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK;
        return m == android.content.res.Configuration.UI_MODE_NIGHT_YES;
    }

    @Override
    public void onConfigurationChanged(android.content.res.Configuration c) {
        super.onConfigurationChanged(c);
        wake();
    }

    /** Avisa a Rust cuando se conecta o retira una USB o una tarjeta SD. */
    private final android.content.BroadcastReceiver mediaReceiver = new android.content.BroadcastReceiver() {
        @Override
        public void onReceive(Context c, Intent i) {
            wake();
        }
    };

    @Override
    protected void onStart() {
        super.onStart();
        try {
            android.content.IntentFilter f = new android.content.IntentFilter();
            f.addAction(Intent.ACTION_MEDIA_MOUNTED);
            f.addAction(Intent.ACTION_MEDIA_UNMOUNTED);
            f.addAction(Intent.ACTION_MEDIA_REMOVED);
            f.addAction(Intent.ACTION_MEDIA_EJECT);
            f.addDataScheme("file");
            if (Build.VERSION.SDK_INT >= 33) registerReceiver(mediaReceiver, f, Context.RECEIVER_EXPORTED);
            else registerReceiver(mediaReceiver, f);
        } catch (Throwable t) {
            Log.w(TAG, "media", t);
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        try {
            unregisterReceiver(mediaReceiver);
        } catch (Throwable ignored) {
        }
    }

    public boolean hasAllFiles() {
        if (Build.VERSION.SDK_INT >= 30) return Environment.isExternalStorageManager();
        return checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED;
    }

    public void requestAllFiles() {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Intent[] tries = {
                        new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + getPackageName())),
                        new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION),
                        new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + getPackageName())),
                };
                for (Intent i : tries) {
                    try {
                        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(i);
                        return;
                    } catch (Throwable t) {
                        Log.w(TAG, "permiso: " + i.getAction(), t);
                    }
                }
                toast("Abre Ajustes › Apps › MiauFiles › Permisos y activa «Acceso a todos los archivos»");
            } else {
                requestPermissions(new String[]{Manifest.permission.READ_EXTERNAL_STORAGE, Manifest.permission.WRITE_EXTERNAL_STORAGE}, 1);
            }
        });
    }

    @Override
    protected void onResume() {
        super.onResume();
        wake(); // al volver de Ajustes, Rust revisa otra vez el permiso
    }

    public String filesDir() {
        return getFilesDir().getAbsolutePath();
    }

    public String deviceName() {
        String n = null;
        try {
            n = Settings.Global.getString(getContentResolver(), "device_name");
        } catch (Throwable ignored) {
        }
        if (n == null || n.isEmpty()) n = Build.MODEL;
        return n;
    }

    // ------------------------------------------------------------------ abrir y compartir

    public void openFile(final String path, final String mime, final boolean chooser) {
        runOnUiThread(() -> {
            File f = new File(path);
            Uri u = MiauProvider.uriFor(f);
            String m = (mime == null || mime.equals("*/*")) ? MiauProvider.mimeOf(f.getName()) : mime;
            Intent i = new Intent(Intent.ACTION_VIEW);
            i.setDataAndType(u, m);
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            try {
                startActivity(chooser ? Intent.createChooser(i, "Abrir con") : i);
            } catch (ActivityNotFoundException e) {
                Intent any = new Intent(Intent.ACTION_VIEW);
                any.setDataAndType(u, "*/*");
                any.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                try {
                    startActivity(Intent.createChooser(any, "Abrir con"));
                } catch (Exception e2) {
                    toast("Ninguna app puede abrir este archivo");
                }
            }
        });
    }

    public void shareFiles(final String paths) {
        runOnUiThread(() -> {
            ArrayList<Uri> uris = new ArrayList<>();
            String type = null;
            for (String p : paths.split("\n")) {
                if (p.isEmpty()) continue;
                File f = new File(p);
                uris.add(MiauProvider.uriFor(f));
                String m = MiauProvider.mimeOf(f.getName());
                if (type == null) type = m;
                else if (!type.equals(m)) {
                    String a = type.split("/")[0], b = m.split("/")[0];
                    type = a.equals(b) ? a + "/*" : "*/*";
                }
            }
            if (uris.isEmpty()) return;
            Intent i;
            if (uris.size() == 1) {
                i = new Intent(Intent.ACTION_SEND);
                i.putExtra(Intent.EXTRA_STREAM, uris.get(0));
            } else {
                i = new Intent(Intent.ACTION_SEND_MULTIPLE);
                i.putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris);
            }
            i.setType(type);
            ClipData cd = ClipData.newRawUri("", uris.get(0));
            for (int k = 1; k < uris.size(); k++) cd.addItem(new ClipData.Item(uris.get(k)));
            i.setClipData(cd);
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            startActivity(Intent.createChooser(i, "Compartir"));
        });
    }

    public void shareText(final String text) {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_SEND);
            i.setType("text/plain");
            i.putExtra(Intent.EXTRA_TEXT, text);
            startActivity(Intent.createChooser(i, "Compartir código"));
        });
    }

    public void copyText(final String text) {
        runOnUiThread(() -> {
            ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            cm.setPrimaryClip(ClipData.newPlainText("MiauFiles", text));
        });
    }

    public void moveToBack() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    /** Colores de las barras del sistema para que combinen con el tema de la app. */
    public void setBars(final int argb, final boolean lightBg) {
        runOnUiThread(() -> {
            getWindow().setStatusBarColor(argb);
            getWindow().setNavigationBarColor(argb);
            View v = getWindow().getDecorView();
            int f = v.getSystemUiVisibility();
            if (lightBg) f |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            else f &= ~(View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
            v.setSystemUiVisibility(f);
        });
    }

    // ------------------------------------------------------------------ compartir hacia MiauFiles

    private void handleIntent(final Intent it) {
        if (it == null || it.getBooleanExtra("miau_handled", false)) return;
        String action = it.getAction();
        final ArrayList<Uri> uris = new ArrayList<>();
        String text = null;
        try {
            if (Intent.ACTION_SEND.equals(action)) {
                Uri u = it.getParcelableExtra(Intent.EXTRA_STREAM);
                if (u != null) uris.add(u);
                else text = it.getStringExtra(Intent.EXTRA_TEXT);
            } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
                ArrayList<Uri> l = it.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                if (l != null) uris.addAll(l);
            } else if (Intent.ACTION_VIEW.equals(action) && it.getData() != null) {
                uris.add(it.getData());
            }
        } catch (Throwable t) {
            Log.w(TAG, "intent", t);
        }
        if (uris.isEmpty() && text == null) return;
        it.putExtra("miau_handled", true);
        final String sharedText = text;
        incomingBusy = true;
        new Thread(() -> {
            File dir = new File(getCacheDir(), "incoming/" + System.currentTimeMillis());
            dir.mkdirs();
            ArrayList<String> done = new ArrayList<>();
            if (sharedText != null) {
                File f = new File(dir, "texto compartido.txt");
                try (FileOutputStream o = new FileOutputStream(f)) {
                    o.write(sharedText.getBytes("UTF-8"));
                    done.add(f.getAbsolutePath());
                } catch (IOException e) {
                    Log.w(TAG, "texto", e);
                }
            }
            for (Uri u : uris) {
                String name = safeName(displayName(u));
                File f = uniqueFile(dir, name);
                try (InputStream in = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(f)) {
                    if (in == null) continue;
                    byte[] buf = new byte[1 << 20];
                    int n;
                    while ((n = in.read(buf)) > 0) o.write(buf, 0, n);
                    done.add(f.getAbsolutePath());
                } catch (Exception e) {
                    Log.w(TAG, "copiar " + u, e);
                    toast("No se pudo importar " + name);
                }
            }
            synchronized (this) {
                incoming.addAll(done);
            }
            incomingBusy = false;
            wake();
        }, "miau-import").start();
    }

    /** Borra copias de «Compartir con MiauFiles» que nadie guardó (de hace más de un día). */
    private void cleanIncoming() {
        File[] dirs = new File(getCacheDir(), "incoming").listFiles();
        if (dirs == null) return;
        long limit = System.currentTimeMillis() - 24 * 60 * 60 * 1000L;
        for (File d : dirs) {
            if (d.lastModified() > limit) continue;
            File[] fs = d.listFiles();
            if (fs != null) for (File f : fs) f.delete();
            d.delete();
        }
    }

    private String displayName(Uri u) {
        String name = null;
        if ("content".equals(u.getScheme())) {
            try (Cursor c = getContentResolver().query(u, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                if (c != null && c.moveToFirst()) name = c.getString(0);
            } catch (Exception ignored) {
            }
        }
        if (name == null) name = u.getLastPathSegment();
        if (name == null || name.isEmpty()) name = "archivo";
        if (!name.contains(".")) {
            String t = getContentResolver().getType(u);
            String ext = t == null ? null : android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(t);
            if (ext != null) name = name + "." + ext;
        }
        return name;
    }

    private static String safeName(String n) {
        n = n.replaceAll("[/\\\\:*?\"<>|\\x00-\\x1f]", "_").trim();
        int slash = n.lastIndexOf('/');
        if (slash >= 0) n = n.substring(slash + 1);
        return n.isEmpty() ? "archivo" : n;
    }

    private static File uniqueFile(File dir, String name) {
        File f = new File(dir, name);
        if (!f.exists()) return f;
        int dot = name.lastIndexOf('.');
        String stem = dot > 0 ? name.substring(0, dot) : name;
        String ext = dot > 0 ? name.substring(dot) : "";
        for (int i = 1; ; i++) {
            f = new File(dir, stem + " (" + i + ")" + ext);
            if (!f.exists()) return f;
        }
    }

    public synchronized String takeIncoming() {
        if (incoming.isEmpty()) return null;
        StringBuilder sb = new StringBuilder();
        for (String s : incoming) sb.append(s).append('\n');
        incoming.clear();
        return sb.toString();
    }

    public boolean incomingBusy() {
        return incomingBusy;
    }

    // ------------------------------------------------------------------ red

    private WifiManager.MulticastLock mlock;
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    private final Set<String> locks = new HashSet<>();

    public void wifiMulticast(boolean on) {
        try {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (on) {
                if (mlock == null) {
                    mlock = wm.createMulticastLock("miaufiles");
                    mlock.setReferenceCounted(false);
                }
                mlock.acquire();
            } else if (mlock != null && mlock.isHeld()) {
                mlock.release();
            }
        } catch (Throwable t) {
            Log.w(TAG, "multicast", t);
        }
    }

    /** Mantiene CPU, Wi‑Fi y pantalla despiertos mientras haya transferencias. */
    public synchronized void transferLock(String key, boolean on) {
        if (on) locks.add(key); else locks.remove(key);
        final boolean hold = !locks.isEmpty();
        try {
            if (hold) {
                if (wakeLock == null) {
                    PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
                    wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "miaufiles:transfer");
                    wakeLock.setReferenceCounted(false);
                }
                if (!wakeLock.isHeld()) wakeLock.acquire(6 * 60 * 60 * 1000L);
                if (wifiLock == null) {
                    WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                    int mode = Build.VERSION.SDK_INT >= 29 ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
                    wifiLock = wm.createWifiLock(mode, "miaufiles");
                    wifiLock.setReferenceCounted(false);
                }
                if (!wifiLock.isHeld()) wifiLock.acquire();
            } else {
                if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
                if (wifiLock != null && wifiLock.isHeld()) wifiLock.release();
            }
        } catch (Throwable t) {
            Log.w(TAG, "locks", t);
        }
        runOnUiThread(() -> {
            if (hold) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        });
    }

    // ------------------------------------------------------------------ Bluetooth (RFCOMM ↔ TCP local)

    private volatile String btError = "";
    private BluetoothServerSocket btServer;

    private BluetoothAdapter adapter() {
        BluetoothManager bm = (BluetoothManager) getSystemService(Context.BLUETOOTH_SERVICE);
        return bm == null ? null : bm.getAdapter();
    }

    private boolean btPermOk() {
        return Build.VERSION.SDK_INT < 31 || checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED;
    }

    public boolean btEnabled() {
        BluetoothAdapter a = adapter();
        return a != null && btPermOk() && a.isEnabled();
    }

    public void btPrepare() {
        runOnUiThread(() -> {
            if (!btPermOk()) {
                requestPermissions(new String[]{Manifest.permission.BLUETOOTH_CONNECT}, 2);
                return;
            }
            BluetoothAdapter a = adapter();
            if (a == null) {
                toast("Este teléfono no tiene Bluetooth");
                return;
            }
            if (!a.isEnabled()) {
                try {
                    startActivity(new Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE));
                } catch (Exception e) {
                    toast("Activa el Bluetooth en Ajustes");
                }
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == 2 && btPermOk()) btPrepare();
        wake();
    }

    public void btOpenSettings() {
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Settings.ACTION_BLUETOOTH_SETTINGS));
            } catch (Exception ignored) {
            }
        });
    }

    public String btPaired() {
        StringBuilder sb = new StringBuilder();
        try {
            BluetoothAdapter a = adapter();
            if (a == null || !btPermOk()) return "";
            for (BluetoothDevice d : a.getBondedDevices()) {
                String n = d.getName();
                sb.append(n == null ? d.getAddress() : n).append('\t').append(d.getAddress()).append('\n');
            }
        } catch (SecurityException e) {
            btError = "Falta el permiso de Bluetooth";
        }
        return sb.toString();
    }

    public String btLastError() {
        return btError;
    }

    public synchronized boolean btStartServer(final int localPort) {
        btStopServer();
        btError = "";
        BluetoothAdapter a = adapter();
        if (a == null) {
            btError = "Este teléfono no tiene Bluetooth";
            return false;
        }
        if (!btPermOk()) {
            btError = "Falta el permiso de Bluetooth (dispositivos cercanos)";
            return false;
        }
        try {
            btServer = a.listenUsingRfcommWithServiceRecord("MiauFiles", BT_UUID);
        } catch (Exception e) {
            btError = "No se pudo escuchar por Bluetooth: " + e.getMessage();
            return false;
        }
        final BluetoothServerSocket srv = btServer;
        new Thread(() -> {
            while (true) {
                BluetoothSocket s;
                try {
                    s = srv.accept();
                } catch (IOException e) {
                    break; // se cerró el servidor
                }
                try {
                    bridge(s, new Socket("127.0.0.1", localPort));
                } catch (IOException e) {
                    try {
                        s.close();
                    } catch (IOException ignored) {
                    }
                }
            }
        }, "miau-bt-server").start();
        return true;
    }

    public synchronized void btStopServer() {
        if (btServer != null) {
            try {
                btServer.close();
            } catch (IOException ignored) {
            }
            btServer = null;
        }
    }

    /** Conecta al teléfono `mac` y devuelve un puerto local; lo que se escriba ahí sale por Bluetooth. */
    public int btConnect(final String mac) {
        btError = "";
        final BluetoothAdapter a = adapter();
        if (a == null || !btPermOk()) {
            btError = a == null ? "Este teléfono no tiene Bluetooth" : "Falta el permiso de Bluetooth";
            return -1;
        }
        final ServerSocket ss;
        try {
            ss = new ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"));
        } catch (IOException e) {
            btError = e.getMessage();
            return -1;
        }
        new Thread(() -> {
            BluetoothSocket bs = null;
            try {
                try {
                    a.cancelDiscovery();
                } catch (SecurityException ignored) {
                }
                BluetoothDevice d = a.getRemoteDevice(mac);
                bs = d.createRfcommSocketToServiceRecord(BT_UUID);
                bs.connect();
                ss.setSoTimeout(60000); // si la app canceló, no esperar para siempre
                Socket local = ss.accept();
                ss.close();
                bridge(bs, local);
            } catch (Exception e) {
                btError = "No se pudo conectar (¿el otro teléfono tiene «Recibir por Bluetooth» activo?): " + e.getMessage();
                try {
                    ss.close();
                } catch (IOException ignored) {
                }
                if (bs != null) try {
                    bs.close();
                } catch (IOException ignored) {
                }
            }
        }, "miau-bt-connect").start();
        return ss.getLocalPort();
    }

    private static void bridge(final BluetoothSocket bs, final Socket local) {
        Thread up = new Thread(() -> {
            pump(bs, local, true);
        }, "miau-bt-up");
        Thread down = new Thread(() -> {
            pump(bs, local, false);
        }, "miau-bt-down");
        up.start();
        down.start();
    }

    private static void pump(BluetoothSocket bs, Socket local, boolean btToLocal) {
        byte[] buf = new byte[64 * 1024];
        try {
            InputStream in = btToLocal ? bs.getInputStream() : local.getInputStream();
            OutputStream out = btToLocal ? local.getOutputStream() : bs.getOutputStream();
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
                out.flush();
            }
        } catch (IOException ignored) {
        }
        // Cuando un lado termina, se cierra todo (el protocolo confirma antes de cerrar).
        try {
            if (btToLocal) local.shutdownOutput();
        } catch (IOException ignored) {
        }
        try {
            if (!btToLocal) bs.close();
        } catch (IOException ignored) {
        }
        if (btToLocal) {
            try {
                local.close();
            } catch (IOException ignored) {
            }
            try {
                bs.close();
            } catch (IOException ignored) {
            }
        }
    }
}
