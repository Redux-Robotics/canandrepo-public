# canandrepo-public

This is a monorepo for Redux Robotics open-source code. 

## Licenses

This repository uses multiple licenses.

Basically:

* The ReduxLib vendor library and ReduxFIFO driver are licensed as `MPL 2.0`.
 * This broadly means if you use/edit source files from these trees, a copyleft is applied to them,
   but this copyleft isn't viral (you can still shared/statically link against them freely).
* Everything else is broadly intended to be dual `MIT OR Apache-2.0`.
 * It is primarily code meant to support interoperating with Redux devices.
 * The build helper program for `ReduxFIFO` (under `reduxfifo/xtask`) is also MIT/Apache2.
   Please feel free to use or adapt portions of it instead of hand-rolling something worse.

If you wish to use code in this repository in a way that may be incompatible with its listed license, contact us at `support@reduxrobotics.com` and we can work something out.

## Installation of ReduxLib

To install ReduxLib, consult https://docs.reduxrobotics.com

## Build guide (for advanced users)

To build things in this repository, you need:

* rustup to install toolchains from https://rustup.rs/
* a copy of LLVM installed (e.g. `libclang-dev` from Debian) to build 
* the current version of WPILib
* A WPILib-compatible JVM (one comes for free in your WPILib install under `wpilib/YEAR/jdk` that you can set as your `JAVA_HOME`)


### Building reduxlib 

First build reduxfifo.
This creates a local Maven repo in `target/maven` with the relevant artifacts.

```shell
$ cd reduxfifo
$ cargo xtask --all configurator headers linuxsystemcore auto
# You can list the valid build targets with `cargo xtask --help`.
```

Then build ReduxLib and create a JSON that adds the build directories as Maven repos.
This is how you can use dev versions of ReduxLib in your robot projects.

```shell
$ cd ReduxLib
$ ./gradlew publish localVendordepJson -PreleaseMode -Poutput=/path/to/your/robot/project/vendordeps
```

## Release checklist

- Ensure that you are targetting the latest WPILib release.
- Update the vendor-json-repo checkout for any schema changes that may have occured.
- Obviously check for functionality
- Tag a release, download the tag after CI passes, and then follow the upload_vdep.sh instructions (TODO: automate!)
- Pr the vendor-json-repo (TODO: automate!)

## AI policy

* We generally follow [the rust-lang guidelines.](https://forge.rust-lang.org/policies/llm-usage.html)
* If it is meant for a human to read, do not make us read long-winded AI slop-prose.
  * At least edit down what the machine spits out to have a higher signal-to-noise ratio. 
* Don't be a [meat proxy.](https://nomeatproxy.com/)
  * Look. The Bagholders of Redux Robotics can all afford AI subscriptions. You don't need to act as free inference.
  * You are responsible for your contributions and submissions to be comprehensible, and we reserve the right to close low-SNR pull requests with prejudice.