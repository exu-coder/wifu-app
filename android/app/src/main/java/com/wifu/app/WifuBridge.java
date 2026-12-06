package com.wifu.app;

/**
 * JNI entry point into the Rust backend. The server binds to loopback only
 * and returns the port it chose, or -1 on failure.
 */
public final class WifuBridge {
    private WifuBridge() {}

    public static native int start(String filesDir, String token);
}
