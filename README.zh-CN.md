# GLKVM RMQ1 的 RustDesk 受控端

简体中文 · [English](README.md)

在 **GLKVM RMQ1** 上运行这个 Rust 服务，就能用官方 RustDesk 客户端查看 RMQ1 的 HDMI 输入，并通过 USB 操作被控电脑的键盘和鼠标。被控电脑无需安装软件。服务每次接受一个桌面会话，登录、视频和键鼠共用一条入站 TCP 连接，无需 RustDesk 账号、ID 服务器或中继。

**默认直连端口为 TCP 21118**。在 RustDesk 地址栏输入 `<设备IP>:21118`，再输入设备密码。客户端需支持 H.264 解码，键盘模式建议选择「映射」。[RustDesk 直连端口说明](https://rustdesk.com/docs/zh-cn/self-host/client-configuration/advanced-settings/#direct-access-port)

## 构建

在项目根目录运行以下命令。产物 `dist/rustdesk-glkvm` 是静态链接的 ARMv7 hard-float Linux 可执行文件，设备端无需安装 Rust、Python 或 protobuf。

```sh
docker build --output type=local,dest=dist .
```

也可在装有 Rust、`protoc` 和 ARM 交叉编译器的 Linux 构建机上使用 Cargo：

```sh
rustup target add armv7-unknown-linux-musleabihf
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc \
  cargo build --locked --release --target armv7-unknown-linux-musleabihf
```

Cargo 的产物位于 `target/armv7-unknown-linux-musleabihf/release/rustdesk-glkvm`。

## 安装到 RMQ1

以下命令用于首次安装。`rmq1` 是示例 SSH 别名，请替换为你以 root 身份登录设备时使用的地址。在构建机上复制程序和启动脚本：

```sh
ssh rmq1 'umask 077; mkdir -p /userdata/rustdesk-glkvm'
scp -O dist/rustdesk-glkvm deploy/S99rustdesk-glkvm rmq1:/userdata/rustdesk-glkvm/
ssh rmq1
```

在设备上生成连接密码并设置文件权限。服务接受 8 至 256 字节的密码，密码文件权限设为 `0600`。如已设置密码，跳过生成步骤。

```sh
cd /userdata/rustdesk-glkvm
chmod 700 rustdesk-glkvm S99rustdesk-glkvm
(umask 077; set -C; head -c 24 /dev/urandom | base64 > password)
cat password
```

### 通过 Tailscale 开机自启

在 RMQ1 上启用 Tailscale 并加入自己的网络，然后注册固件的自定义启动脚本：

```sh
mkdir -p /etc/kvmd/user/scripts
ln -s /userdata/rustdesk-glkvm/S99rustdesk-glkvm /etc/kvmd/user/scripts/S99rustdesk-glkvm
./S99rustdesk-glkvm start
tailscale ip -4
```

脚本等待 `tailscale0` 获得 IPv4 地址后才监听。将上条命令显示的地址填入 RustDesk，即可使用默认端口连接。可用 `./S99rustdesk-glkvm status` 查看进程状态，或用 `./S99rustdesk-glkvm restart` 重启。实际监听地址和启动错误记录在 `/run/rustdesk-glkvm.log`。

### 在局域网前台运行

也可直接绑定 RMQ1 的局域网地址。将下面的占位符换成设备实际地址。省略 `--listen` 时只监听回环接口，`--port` 可覆盖默认端口。

```sh
./rustdesk-glkvm --listen '<设备局域网IP>' --password-file password
```

密码挑战应答用于登录认证，直连协议本身不加密视频和输入。跨网络连接时可使用 Tailscale 加密传输。

## 硬件适配与许可

实测型号为 **GLKVM RMQ1**，固件为 `rmq1-1.8.5-release1`（armv7l）。程序通过 `/tmp/need_ustreamer` 按需启动采集，从 `/dev/shm/kvmd::ustreamer::h264` 读取硬件编码的 H.264 帧。键盘使用 `/dev/hidg0` 的 8 字节报告，绝对鼠标使用 `/dev/hidg1` 的 7 字节报告。适配其他型号或固件时需核对 uStreamer v8 共享内存布局和 USB HID 描述符。

项目采用 AGPL-3.0-only 许可证，协议定义取自 RustDesk 1.5.5。[许可证](LICENSE) · [上游协议定义](https://github.com/rustdesk/rustdesk/blob/1.5.5/libs/base/protos/message.proto)
