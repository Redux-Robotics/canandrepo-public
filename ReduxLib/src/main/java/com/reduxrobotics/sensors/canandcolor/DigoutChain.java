// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

package com.reduxrobotics.sensors.canandcolor;

/// Builder class for digout slot chains.
/// 
/// **Most users will probably want to look at {@link RGBDigoutConfig} or {@link HSVDigoutConfig} instead.**
/// 
/// These get passed to {@link DigoutChannel#configureSlotsAdvanced(DigoutChain...)} to configure digout slots.
/// For more information on advanced digout slot configuration, see {@link DigoutSlot}.
class DigoutChain {
    DigoutSlotBuilder[] slots = new DigoutSlotBuilder[16];
    int len = 0;

    DigoutChain() {
        for (int j = 0; j < slots.length; j++) {
            slots[j] = new DigoutSlotBuilder(this);
        }
    }

    /// Starts a digout slot chain.
    /// 
    /// This is the method you want to use to configure digouts with.
    /// @return a builder object for the first slot in the chain.
    /// @see DigoutSlot
    public static DigoutSlotBuilder start() {
        DigoutChain inst = new DigoutChain();
        for (int j = 0; j < inst.slots.length; j++) {
            inst.slots[j] = new DigoutSlotBuilder(inst);
        }
        inst.len = 1;
        return inst.slots[0];
    }

    DigoutSlotBuilder increment() {
        if (len >= slots.length) {
            throw new IllegalArgumentException("digout chains must be 16 slots or less");
        }
        len += 1;
        return slots[len];
    }

    DigoutChain finish() {
        if (len >= slots.length) {
            throw new IllegalArgumentException("digout chains must be 16 slots or less");
        }
        len += 1;
        return this;
    }

    /// Gets the length of the digout chain.
    /// @return digout chain length.
    public int length() {
        return len;
    }

    /// Fetches the {@link DigoutSlot} configuration at the current index of the chain.
    /// @param index index to fetch from
    /// @return digout slot or exception if out of bounds.
    public DigoutSlot getSlot(int index) {
        if (index > length()) {
            throw new IllegalArgumentException(
                String.format("slot index %d out of bounds for chain of length %d", index, length())
            );
        }
        return slots[index].slot;
    }

}
