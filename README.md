# RustDesk host for GLKVM RMQ1

[简体中文](README.zh-CN.md) · English

Run this Rust service on a **GLKVM RMQ1** to view its HDMI input in the official RustDesk client and control the attached computer through USB keyboard and mouse emulation. The attached computer needs no software. The host accepts one desktop session at a time. Authentication, video and input share one inbound TCP connection, with no RustDesk account, ID server or relay required.

**The default direct-IP port is TCP 21118.** Enter `<device-IP>:21118` in RustDesk and supply the device password. The client needs H.264 decoding. For keyboard input, select Map mode. [RustDesk direct-access port documentation](https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/#direct-access-port)

## Build

Run the following command from the project root. It produces `dist/rustdesk-glkvm`, a statically linked ARMv7 hard-float Linux executable. The RMQ1 does not need a Rust, Python or protobuf installation.

```sh
docker build --output type=local,dest=dist .
```

Alternatively, use Cargo on a Linux build machine with Rust, `protoc` and an ARM cross-compiler installed:

```sh
rustup target add armv7-unknown-linux-musleabihf
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc \
  cargo build --locked --release --target armv7-unknown-linux-musleabihf
```

The Cargo binary is at `target/armv7-unknown-linux-musleabihf/release/rustdesk-glkvm`.

## Install on the RMQ1

These commands are for a first installation. Replace the example SSH alias `rmq1` with the address you use to log in to the device as root. From the build machine, copy the executable and startup script:

```sh
ssh rmq1 'umask 077; mkdir -p /userdata/rustdesk-glkvm'
scp -O dist/rustdesk-glkvm deploy/S99rustdesk-glkvm rmq1:/userdata/rustdesk-glkvm/
ssh rmq1
```

On the device, set the file permissions and generate a connection password. The service accepts passwords of 8 to 256 bytes. Set the password file mode to `0600`. Skip password generation if you already have one.

```sh
cd /userdata/rustdesk-glkvm
chmod 700 rustdesk-glkvm S99rustdesk-glkvm
(umask 077; set -C; head -c 24 /dev/urandom | base64 > password)
cat password
```

### Start at boot with Tailscale

Enable Tailscale on the RMQ1 and join your tailnet. Register the startup script with the firmware:

```sh
mkdir -p /etc/kvmd/user/scripts
ln -s /userdata/rustdesk-glkvm/S99rustdesk-glkvm /etc/kvmd/user/scripts/S99rustdesk-glkvm
./S99rustdesk-glkvm start
tailscale ip -4
```

The script waits for `tailscale0` to acquire an IPv4 address before binding. Enter the address printed by the last command in RustDesk to connect on the default port. Use `./S99rustdesk-glkvm status` to check process status or `./S99rustdesk-glkvm restart` to restart. The listening address and startup errors are logged to `/run/rustdesk-glkvm.log`.

### Run in the foreground on a LAN

To bind to a LAN interface, replace the placeholder with the RMQ1's LAN address. Omitting `--listen` binds to loopback only. Use `--port` to override the default.

```sh
./rustdesk-glkvm --listen '<device-LAN-IP>' --password-file password
```

The password challenge authenticates the session. Direct-IP mode carries unencrypted video and input. Use an encrypted transport such as Tailscale when connecting across networks.

## Hardware compatibility and license

Tested on the **GLKVM RMQ1** running firmware `rmq1-1.8.5-release1` (armv7l). The host requests capture through `/tmp/need_ustreamer` and reads hardware-encoded H.264 frames from `/dev/shm/kvmd::ustreamer::h264`. The keyboard uses 8-byte reports on `/dev/hidg0`, and the absolute mouse uses 7-byte reports on `/dev/hidg1`. Other models or firmware versions require checking the uStreamer v8 shared-memory layout and USB HID descriptors.

The project is licensed under AGPL-3.0-only and uses the RustDesk 1.5.5 protocol definitions. [License](LICENSE) · [Upstream protocol definitions](https://github.com/rustdesk/rustdesk/blob/1.5.5/libs/base/protos/message.proto)
