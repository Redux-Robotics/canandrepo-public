// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

package com.reduxrobotics.canand;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;

public class ReduxJNITest {
    @Test
    void jniLinkTest() {
        // Verify that libreduxfifo loads and JNI symbols resolve cleanly.
        assertEquals(0, ReduxJNI.init());
    }
}
