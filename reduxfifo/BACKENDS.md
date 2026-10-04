# Backends

The ReduxFIFO vendor driver supports connecting to a variety of CAN backends, including virtual backends.

## SocketCAN backend

This is of the form `socketcan:{bus_name}`, e.g. `socketcan:can_s0` for bus 0 on a Systemcore.

This backend is only supported on Linux.

The bus does not have to immediately exist; the runtime will dynamically manage the SocketCAN connection to connect to any available socketcan bus with the given name.

The runtime will dynamically infer if the bus is FD-capable by reading the value from `/sys/class/net/{bus_name}/mtu`.

## RdxUSB

`rdxusb:{channel}.{vid}.{pid}.{serial number}`

Work in progress.

## SLCAN

All SLCAN buses are assumed to be 2.0B @ 1 Mbps.

`slcan:{baud}.{path}` e.g. `slcan:1000000./dev/ttyUSB0`

## Loopback

`loopback:{any name here}`

Any messages sent on loopback will be received by any session listening on loopback.
This may cause issues with simulated devices that assume CAN ID conflicts by receiving messages they expected to be the only ones sending.

## CANLink (legacy)

`canlink:ws://10.43.22.2:7244`

This will connect to pre-ReduxFIFO ReduxLib instances (pre-2026) that provided a CAN websocket.

## ReduxFIFO Websocket

`ws://host:port/path` e.g. `ws://robot.local:7244/ws/0`

This will connect to another ReduxFIFO instance.

## Simulation

When ReduxFIFO is compiled with the `simulation` feature, bus strings prefixed with `?` will be aliased to a loopback-based backend. This is to allow desktop sim to run user code unmodified, as ReduxLib will always open buses with the `?` prefix. 

To force the specific use of a backend, you must manually include the relevant string.