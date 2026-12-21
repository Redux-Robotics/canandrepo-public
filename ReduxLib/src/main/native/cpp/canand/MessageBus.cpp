// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

#include "redux/canand/MessageBus.hpp"
#include "redux/canand/CanandEventLoop.hpp"
#include "ReduxCore.h"
#include "ReduxFIFO.h"
#include <stdexcept>
#include <format>

namespace redux::canand {
    MessageBus MessageBus::ByBusString(std::string busString) {
        uint16_t bus = 0;
        redux::canand::EnsureCANLinkServer();
        
        ReduxFIFO_Status status = ReduxFIFO_OpenBus(busString.c_str(), &bus);
        if (status != 0) {
            const char* msg = ReduxFIFO_ErrorMessage(status);
            throw std::runtime_error(std::format("Failed to open bus `{}`: {}", busString, msg));
        } else {
            if (ReduxCore_OpenBusById(bus) < 0) {
                throw std::runtime_error(std::format("Failed to open bus `{}`: event loop not initialized", busString));
            }

            return MessageBus{bus};
        }
    }
}