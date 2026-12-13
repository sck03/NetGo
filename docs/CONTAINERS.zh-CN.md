# Docker 服务端

容器版运行在 Debian 12/13 amd64 或 arm64 主机，要求已安装 Docker Engine 和 Compose v2、可用的 `/dev/net/tun`，以及独占的 NetGo 端口和接口。首次在 GitHub Actions 手动运行 **Container server**，勾选 `publish` 后才会出现可安装的 GHCR 镜像。仓库提交本身不会发布镜像；若供匿名安装，发布后须在 GitHub Package 设置中将包可见性设为 public。

原生安装与容器安装共用固定的站点路径，不在同一台主机上并存。当前不支持 rootless Docker、Docker Desktop 和多租户容器实例；运行组件使用 host 网络，以访问实际 LAN 接口和本机回环管理监听。

## 安装与卸载

从已审核的仓库版本取得 `install-container.sh`，以下命令由 root 执行。版本号须替换为已经发布的镜像版本，也可以直接填写镜像摘要：

```sh
NETGO_IMAGE=ghcr.io/sck03/netgo-server:v0.3.1 bash install-container.sh
```

脚本从镜像提取匹配的 Go 安装器，检查平台、协议及 schema，把镜像固定到不可变摘要；最终安装的维护程序与 Compose 定义均从该摘要对应镜像提取，然后打开 `ng` 菜单。首次配置沿用现有 LAN 探测、独立端口、证书、管理员、路由节点注册和客户端导出流程。自定义证书与端口、VPS 配对、443 共享仍通过同一菜单配置。

```sh
ng                              # 配置、状态、网络、证书、升级菜单
ng uninstall --yes              # 移除受管服务和网络规则，保留数据与镜像
bash install-container.sh start # 恢复保留的安装
ng uninstall --yes --purge      # 明确删除有归属标记的实例配置、证书和数据库
```

`--purge` 不删除 Docker 引擎、其他容器、全局镜像、安装器及恢复备份。再次运行安装脚本会恢复程序入口；已清空数据时重新完成首次配置。卸载失败保留 `uninstalling` 状态，可重试；外部修改过的受管文件会使操作停止并保留现场。

从 `uninstalled` 恢复时，先检查全部文件和快捷命令的归属，再补齐缺失项。中断后重试可复用目标完全相同的快捷链接和内容完全相同的 `netgo-container.service`；不同内容或链接目标仍拒绝覆盖。只有 daemon-reload 和 enable 成功后才记录为 installed，避免恢复失败留下不可重试的入口。

## 组件与持久化

普通业务服务、管理服务、Relay、Caddy、frpc、DDNS 以 UID/GID 991 运行；专用路由节点和 helper 仅获得各自需要的网络或文件权限。所有服务使用只读镜像根目录、有限临时空间及日志轮转。Docker socket 只由主机上的维护程序访问，不挂入应用容器。`tools` 为一次性维护服务，不随普通服务启动。

| 位置 | 内容 |
| --- | --- |
| `/opt/netgo/container/netgoctl` | 与容器版本匹配的主机维护程序 |
| `/opt/netgo/compose.yml`、`container.env` | 受管运行定义与固定镜像摘要 |
| `/etc/netgo` | 站点配置、渲染结果、证书、安装状态和网络恢复记录 |
| `/var/lib/netgo` | 产品数据库、远控密钥、管理凭据 JSON |
| `/var/lib/netbird-server` | 上游身份与管理状态 |
| `/var/lib/netgo-router` | 专用路由节点身份和配置 |
| `/var/lib/netgo-caddy` | 网关运行数据 |
| `/run/netgo-helper`、`/run/netgo-router` | 主机启动时重建的 IPC 目录 |
| `/run/netgo-ddns` | 主机创建的 DDNS 地址输入目录，仅向 DDNS 容器只读挂载 |

host 网络不使用 `ports:` 映射，也不在容器内设置主机 `net.*` sysctl。主机维护程序记录原有 IPv4 forwarding 值，应用受管网络规则，卸载时恢复。主机的 `netgo-container.service` 在 Docker 启动后重建 IPC、恢复网络及路由连接；容器内部不运行 systemd。

就绪探测检查产品协议响应、已认证管理 API、路由节点连接和 helper IPC。它不代表实际 LAN、NAT、Relay 或远控媒体链路已经验收。

文件模式 DDNS 使用 `examples/ddns-wan-file.json`。主机维护程序创建 `/run/netgo-ddns`，权限 0750、归属 root:991；受信地址采集程序以 root 原子写入 `wan1.ip`，文件采用 root:991、0640，使容器中的 UID/GID 991 可读且不能写入。Compose 内的 `AddressFile` 必须直接位于此目录，启动校验拒绝未挂载路径。目录在主机重启后重建，采集程序需要重新写入新鲜地址；缺失、过期或非法地址只记录错误并保持原 DNS，不发布猜测结果。默认服务管理 `/etc/netgo/ddns.json` 中的一个记录，多 WAN 的独立实例需要各自的配置和 RecordID。

## 升级、回滚与恢复

```sh
mkdir -p /root/netgo-backups
ng container-upgrade --image ghcr.io/sck03/netgo-server:v0.3.2 --output /root/netgo-backups/before-0.3.2.enc
ng container-rollback
ng container-recover
```

升级校验镜像和 CLI 的 protocol/schema，固定摘要，在所有容器写入者停止后对五个配置/数据目录做加密一致性备份，再切换镜像和 Compose 定义。密码至少 12 字节，交互输入，不放在命令行。内置备份输入上限仍为 256 MiB；大型站点需采用外部一致性快照。

升级前先检查备份容量；空根目录和空子目录会完整保存。停止 Compose 后还会按当前归属清理宿主机旁路由及重定向规则，恢复后检查受管路由表为空再重建；遇到外部规则保持失败并保留现场。独立 DDNS 的运行状态纳入事务。

容器回滚同时恢复上一镜像与其升级前数据；回滚前也保存当前状态。升级或回滚失败时尝试恢复原数据和运行定义，恢复失败则保持停止并留下事务记录。若断电后存在 `/opt/netgo/container-transaction.json`，运行 `ng container-recover` 并输入原备份密码。不要手工覆盖事务中的文件；恢复程序会验证归属、CLI 摘要和备份目录映射。

数据恢复使用每个目标文件系统内的准备目录，完成校验后再替换，支持 `/etc`、`/var` 与 `/opt` 位于不同文件系统。恢复前目录以 `.netgo-before-restore-*` 后缀保留，确认恢复结果后由管理员清理。解密暂存目录位于 `/opt/netgo/restore-*`，正常完成或校验失败时自动移除；进程被强制终止留下的目录仍含敏感数据，应在确认恢复结果后清理。尚未激活的准备目录也会自动回收。

仅接受相同 protocol/schema 的版本切换；旧数据库、旧原生布局和旧纯文本凭据不做迁移。保持源代码、补丁、镜像及维护程序来自同一发行版本。

## 构建检查与手动发布

推送到 `main` 时，修改 `deploy/container/`、`tests/container/`、`scripts/container-*.py`、`.dockerignore`、`upstream/versions.lock.json` 或容器工作流会触发 amd64 和 arm64 原生镜像检查。自动检查只使用 runner 上的本地镜像，不登录或推送 GHCR。新检查可取消尚未完成的自动检查，手动发布独立排队。

在 GitHub Actions 选择 **Container server → Run workflow**：

- `version`：填写新 SemVer，不带 `v`，不使用 `+build`；留空读取 `VERSION`。
- `architecture`：`amd64`、`arm64` 或 `both`；各架构用原生 runner 构建。
- `publish`：默认关闭，只构建并检查；开启后向 GHCR 推送。
- `latest`：只有稳定版本并同时构建两种架构时可开启。

工作流构建使用锁定工具链及 NetBird/Dex 补丁。每种架构构建后，先验证 Compose 的 `managed` 配置、运行服务启动和重启测试，再检查 CLI 版本和镜像内的运行依赖。启用发布时，先推送按运行编号隔离的架构镜像，所有目标成功后再合成版本 manifest。已有版本标签拒绝覆盖，`latest` 最后更新。发布附带 SBOM 和 provenance，安装器最终记录 digest。首次设置 GHCR 公共可见性及仓库令牌包权限属于 GitHub 仓库管理配置。

## 隔离容器验证

在 Linux 仓库根目录运行。需要 Go、Docker 和 Compose，且本机已有与主机架构匹配的测试镜像。下面使用工作流构建后的本地标签 `netgo-check:local`。脚本不拉取镜像，不启动现有 Compose 项目。

```sh
mkdir -p .cache/tests/container
CGO_ENABLED=0 go test -tags container_smoke -c -o .cache/tests/container/smoke ./tests/container
sh tests/container/smoke.sh netgo-check:local .cache/tests/container/smoke
```

`tests/container/smoke.sh` 以 UID 991 在只读根文件系统上运行测试，禁用外部网络、全部 capabilities 和提权。配置、数据库和 helper 套接字使用独立 tmpfs。测试程序在同一容器里两次启动正式入口脚本，检查 API v2 健康响应、首页、JS、CSS、`netgoctl server probe` 和正常退出。第一次启动验证模拟网关断连及恢复，并初始化管理员。第二次启动验证重复初始化被拒绝、32 字节签名种子未变化。服务产生 `ERROR` 日志会导致测试失败。只通过脚本启动测试二进制。

2026-12-13，Debian 13 amd64 使用 `378426a` 的最小测试镜像通过 `start` 和 `restart`。随后 [`cc66c77` 的双架构构建](https://github.com/sck03/NetGo/actions/runs/49121713985) 使用正式 Dockerfile，在 amd64 和 arm64 原生 runner 上分别完成镜像构建、组件检查与隔离测试。

[`ab9f17a` 的双架构复测](https://github.com/sck03/NetGo/actions/runs/49124747508) 将前端检查扩大到全部 `npm test` 用例，Go 测试覆盖模型、存储、账号和 API。amd64 和 arm64 的构建与隔离测试均通过，`publish` 任务已跳过。

隔离测试中的管理接口和 helper 使用测试替身。重启覆盖同一容器中的服务进程。容器重建、宿主机重启、真实 NetBird 和网关、宿主网络及升级回滚仍须单独验证。本次未向 GHCR 发布镜像。

## 手动快照（2026-11-29）

手动备份与升级共用运行方式检查，不再只查看宿主机上的产品单元。执行 `ng container-stop` 后使用 `ng backup --output /root/netgo-backups/site.enc`，完成后使用 `ng container-start`。维护器检查整个 Compose 项目的容器状态，包含一次性工具容器；查询失败、运行、重启或暂停状态均拒绝备份。数据目录包含 Caddy，安装元数据缺失或无法识别时不会猜测为 systemd。备份文件输出目录应位于五个数据根目录之外。
