// Copyright (c) Bagholders of Redux Robotics and other contributors.
// This is open source and can be modified and shared under the Mozilla Public License v2.0.

package com.reduxrobotics.canand;

import org.wpilib.hardware.bus.CANPort;
import org.wpilib.hardware.hal.HALUtil;

/// Class representing message buses that may exist on a robot.
/// 
/// ## Opening a message bus
/// 
/// Message buses can be opened with the {@link #byBusString} or {@link #fromHostCANPort} methods.
/// The latter delegates to the former in order to instruct the ReduxFIFO driver to send/receive CAN messages.
/// 
/// Bus strings are typically of the form:
/// ```text
/// {backend}:{parameters}
/// ```
/// 
/// e.g. 
/// ```text
/// socketcan:can_s0
/// ```
/// 
/// where `{backend}` is a specific bus "backend", while the parameters are backend-specific.
/// 
/// ## Supported backends
/// 
/// The following bus backends are supported:
/// * SocketCAN (used on Systemcore)
/// * Simulated loopback buses
/// * RdxUSB (pending firmware support)
/// * SLCAN
/// * Other ReduxFIFO websockets
/// 
/// ## SocketCAN buses
/// 
/// These are the primary type of bus used on live robots.
/// They are only supported when the host operating system is Linux.
/// 
/// These buses are assumed to already be "up" and ReduxFIFO will not auto-configure these buses automatically;
/// that is the responsibility of system services.
/// 
/// ReduxFIFO will automatically detect if the bus is FD capable by reading the maximum packet width
/// from `/sys/class/net/{bus_name}/mtu`.
/// 
/// ### Bus string format
/// 
/// `socketcan:{bus_name}` e.g. `socketcan:can_s0` to open a bus named `can_s0`.
/// 
/// ## Loopback buses
/// 
/// Loopback buses exist purely in software and are opened by default with {@link #fromHostCANPort} on 
/// simulation platforms.
/// 
/// Loopback buses exist in a two-tiered namespacing system with "ports" and "nets".
/// 
/// Buses that share a "net" are inter-linked with each other; messages sent on one bus will
/// be sent to all other listeners on buses with the same net.
/// 
/// The "port" is largely to disambiguate simulated devices that may exist on each net and to 
/// avoid receiving the same messages that were sent on the bus.
/// 
/// ### Bus string format
/// 
/// `lo:{port}.{net}`
/// 
/// * The name of a `port` can be composed of any UTF-8 characters except for the period `.`
/// * The name of a `net` can be any UTF-8 string following.
/// 
/// `lo:host.socketcan:can_s0` to use a net of `socketcan:can_s0` and a port of `host`.
/// 
/// 
public class MessageBus {
    private int fd;

    MessageBus(int busDescriptor) {
        fd = busDescriptor;
    }

    /// Returns an object representing the specified Systemcore bus index.
    /// 
    /// Internally, these are SocketCAN buses on a live Systemcore.
    /// 
    /// In desktop simulation, this diverts to a loopback bus with a net of `socketcan:{bus_name}`
    /// and a 
    /// `lo:host.socketcan:{bus_name}` where `{bus_name}` is the corresponding SystemCore bus name, e.g. `can_s0`.
    /// 
    /// To override this behavior (e.g. to use real devices), use {@link #byBusString}
    /// directly and a device constructor that takes {@link MessageBus}.
    /// 
    /// @param port the port
    /// @return a message bus.
    public static MessageBus fromHostCANPort(CANPort port) {
        String s = "socketcan:" + CanandUtils.canPortBus(port);
        if (HALUtil.getHALRuntimeType() == HALUtil.RUNTIME_SYSTEMCORE) {
            return byBusString(s);
        } else {
            return byBusString("lo:host." + s);
        }
    }

    /// Returns an object corresponding to a specific bus descriptor value.
    ///
    /// It is generally preferable to use this function instead of the constructor to avoid object 
    /// creation churn.
    /// @param busDescriptor the descriptor value
    /// @return a new bus object associated with that bus descriptor. Equality can be checked between two bus objects with {@link #equals}
    public static MessageBus byDescriptor(int busDescriptor) {
        return new MessageBus(busDescriptor);
    }

    /// Gets a MessageBus instance from a bus string.
    /// 
    /// ## SocketCAN backends
    /// 
    /// This is of the form `socketcan:{bus_name}`, e.g. `socketcan:can_s0` for bus 0 on a Systemcore.
    ///
    /// This backend is only supported on Linux, be it the robot itself or desktop computers.
    ///
    /// The bus does not have to immediately exist; the runtime will dynamically manage the SocketCAN connection to connect to any available socketcan bus with the given name.
    /// The runtime will dynamically infer if the bus is FD-capable by reading the value from `/sys/class/net/{bus_name}/mtu`.
    /// 
    /// ## Loopback ports
    /// 
    /// Loopback buses are specified in the form `lo:{port}.{net}` e.g.
    /// `lo:host.socketcan:0` has a `port` of `host` and a `net` of `socketcan:0`
    /// Loopback buses can see messages sent from other loopback buses with the same `net`,
    /// but cannot see their own sent messages.
    /// 
    /// In simulation, when {@link #fromHostCANPort} is used by default, a loopback bus is opened instead of the actual bus,
    /// allowing for simulated CAN traffic to be routed.
    /// 
    /// @param busString bus string.
    /// @return bus object
    public static MessageBus byBusString(String busString) {
        CanandEventLoop.getInstance();
        return new MessageBus(ReduxJNI.openBusByString(busString));
    }

    /// Returns the descriptor ID associated with the CAN bus object. 
    /// 
    /// Generally not needed to be used directly.
    /// @return the descriptor ID.
    public int getDescriptor() {
        return fd;
    }

    /// Returns whether two bus objects refer to the same bus.
    /// @param other other bus object to compare against
    /// @return whether or not they refer to the same bus
    @Override
    public boolean equals(Object other) {
        return other instanceof MessageBus && getDescriptor() == ((MessageBus) other).getDescriptor();
    }

    /// Describe the message bus, assuming it is valid.
    /// @return a bus description string
    public String describe() {
        return ReduxJNI.describeBus(fd);
    }

    @Override
    public int hashCode() {
        return getDescriptor();
    }

}
