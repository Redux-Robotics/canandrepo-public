// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

#include <string.h>
#include "redux/canand/CanandDevice.hpp"
#include "redux/canand/CanandUtils.hpp"
#include "ReduxCore.h"
#include <chrono>
#include <wpi/system/Timer.hpp>
#include <format>
#include <iostream>
#include <cstdio>


namespace redux::canand {


void CanandDevice::CheckReceivedFirmwareVersion() {
    std::lock_guard<std::mutex> guard(settingRecvLock);
    if (!receivedFirmwareVersion.has_value()) {
        // yell that the device may not be on bus
        std::cerr << std::format( 
            "{} did not respond to a firmware version check"
            "-- is the device powered and connected to the robot?\n", 
            GetDeviceName()
        );
        return;
    }

    CanandFirmwareVersion version = *receivedFirmwareVersion;
    CanandFirmwareVersion minVersion = GetMinimumFirmwareVersion();
    if (version.ToSettingData() < minVersion.ToSettingData()) {
        std::cerr << std::format( 
        "{} is running too old firmware (v{}.{}.{}) < minimum v{}.{}.{})"
        "-- please update the device at to avoid unforeseen errors!\n",
        GetDeviceName(),
        version.year, version.minor, version.patch,
        minVersion.year, minVersion.minor, minVersion.patch);
    }
}



bool CanandDevice::IsConnected(wpi::units::second_t timeout) {
    if (!lastMessageTs.has_value()) { return false; }
    return (wpi::Timer::GetMonotonicTimestamp() - lastMessageTs.value_or(0_ms)) <= timeout;
}

void CanandDevice::PreHandleMessage(CanandMessage& msg) {
    lastMessageTs = msg.GetTimestamp();
    if (msg.GetApiIndex() == details::Message::kReportSetting && msg.GetLength() >= 7) {
        uint8_t* data = msg.GetData();
        if (data[0] == details::Setting::kFirmwareVersion) {
            std::lock_guard<std::mutex> settingRecvGuard(settingRecvLock);
            receivedFirmwareVersion = CanandFirmwareVersion{*(uint16_t*) (data + 3), data[2], data[1]};
        }
    }
}

std::string CanandDevice::GetDeviceName() {
    return std::format("{}[device_id={}]", GetDeviceClassName(), GetAddress().GetDeviceId());
}

}