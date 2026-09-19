// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

package com.reduxrobotics.sensors.canandcolor;

/// Low-level enum corresponding to digout slot opcodes.
/// 
/// For more information see {@link DigoutSlot}
enum DigoutOperation {

    /// LHS equals RHS
    EQUALS(CanandcolorDetails.Enums.SlotOpcode.kEquals),
    /// LHS less than RHS
    LESS_THAN(CanandcolorDetails.Enums.SlotOpcode.kLessThan),
    /// LHS greater than RHS
    GREATER_THAN(CanandcolorDetails.Enums.SlotOpcode.kGreaterThan),
    /// LHS less than or equals RHS
    LESS_THAN_OR_EQUALS(CanandcolorDetails.Enums.SlotOpcode.kLessThanOrEquals),
    /// LHS greater than or equals RHS
    GREATER_THAN_OR_EQUALS(CanandcolorDetails.Enums.SlotOpcode.kGreaterThanOrEquals),
    /// previous slot true for RHS milliseconds
    PREV_SLOT_TRUE(CanandcolorDetails.Enums.SlotOpcode.kPrevSlotTrue),
    /// previous slot chain true for RHS milliseconds
    PREV_SLOT_CHAIN_TRUE(CanandcolorDetails.Enums.SlotOpcode.kPrevClauseTrue) ;
    private int index;
    DigoutOperation(int index) { this.index = index; } 

    /// Gets the corresponding index for the value in question.
    /// @return the index for the opcode (used in serialization)
    public int getIndex() { return index; }

    /// Returns a corresponding opcode from the given index.
    /// @param idx the index to fetch.
    /// @return a valid opcode. If invalid, returns equals immidiate.
    public static DigoutOperation fromIndex(int idx) {
        return switch (idx) {
            case CanandcolorDetails.Enums.SlotOpcode.kEquals -> EQUALS;
            case CanandcolorDetails.Enums.SlotOpcode.kLessThan -> LESS_THAN;
            case CanandcolorDetails.Enums.SlotOpcode.kGreaterThan -> GREATER_THAN;
            case CanandcolorDetails.Enums.SlotOpcode.kLessThanOrEquals -> LESS_THAN_OR_EQUALS;
            case CanandcolorDetails.Enums.SlotOpcode.kGreaterThanOrEquals -> GREATER_THAN_OR_EQUALS;
            case CanandcolorDetails.Enums.SlotOpcode.kPrevSlotTrue -> PREV_SLOT_TRUE;
            case CanandcolorDetails.Enums.SlotOpcode.kPrevClauseTrue -> PREV_SLOT_CHAIN_TRUE;
            default -> EQUALS;
        };
    }

}