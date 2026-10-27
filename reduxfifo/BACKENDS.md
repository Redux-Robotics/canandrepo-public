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

`lo:{port}.{net}`, e.g. `lo:host.socketcan:can_s0`.

Buses that share a `net` see each other's messages; messages sent on a bus are delivered to every other
port on the same net, but never back to the sending port. Delivered messages are retagged with the
receiving bus's ID and given the current monotonic timestamp if the sender left it zero.

This is the backend used by ReduxLib in desktop simulation.


## ReduxFIFO Websocket

`ws://host:port/path` e.g. `ws://robot.local:7244/ws/0`

This will connect to another ReduxFIFO instance.

## Simulation

ReduxLib's `MessageBus.fromHostCANPort` opens `lo:host.socketcan:{bus}` on simulation platforms and
`socketcan:{bus}` on Systemcore, so code that uses it runs unmodified in both places.

Simulated devices should open `lo:device.{net}` (or any other port name) on the same `net` to exchange
messages with the host.

To use a real backend anyway, pass an explicit bus string via `MessageBus.byBusString`.