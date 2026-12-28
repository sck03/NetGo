# 部署与运维

本版站点 API 3、数据库 schema 12、远控传输协议 5。首次部署使用全新数据目录。升级开发环境时先核对各包 `BUILDINFO.json` 的提交和版本，停止旧服务并单独保留原配置、密钥和数据库快照。站点、helper、后台服务、媒体库与客户端应配套更新。旧 schema 不提供就地迁移，旧备份只能配合对应版本恢复。

Linux 包含 netgo-server、netgo-helper、netgoctl、netgo-ddns 和 rathole。从新构建包运行 `sudo sh install-server.sh`，然后运行 `sudo ng` 进入配置菜单。HTTP 服务以 netgo 用户运行，helper 以特权身份运行；配置、密钥与数据库分离，数据在 `/var/lib/netgo`，配置在 `/etc/netgo`，helper socket 在 `/run/netgo`。

```sh
sudo ng init --host 192.168.1.10 --lan-interface eth0 --lan-cidr 192.168.1.0/24
sudo ng admin --alias admin
sudo ng service start
sudo ng export --output /path/to/netgo-site.json
sudo ng doctor
```

站点使用 HTTPS 10443、WireGuard UDP 18500、站点远控 TCP 29990。VPS 使用 Noise 反向隧道 27000、Rust TLS 中继 28443 或共享 443、STUN 3478。内部控制转发与 UDP 转发仅供 rathole / relay 使用。防火墙按实际选用路径开放。

独立直连使用共享电脑的 TCP 29991。两端先确认路由可达，入站规则仅允许需要连接的来源。多网卡时在「共享本机」填写对方可达的本机 IP 并重新复制邀请。邀请和本机授权分开处理，授权前核对设备。通过「偏好设置」撤销已记住的直连授权。站点授权用户的免确认选项仅影响站点共享。关闭主窗口会结束当前共享，需要继续共享时请最小化。

LAN 通过 `ng pair --host <VPS IP> --output <配对包>` 生成配对资料；可选 `--shared443`。VPS 安装新 VPS 包后使用 `ngv import-vps --input <配对包>`，再启动服务。LAN rathole-client 和 DDNS unit 在相应配置存在时启动。配对包含私钥，按密钥材料保存。

互联网出口通过 `ng bypass --gateway <LAN 网关> --dns <地址>` 配置，再创建并授权 internet 资源。helper 设置 IPv4 转发与专用策略表，nftables 只允许有租约的资源。客户端重新连接取得最新授权。

管理台的已登记设备只统计客户端终端，浏览器登录不占用设备配额。有效网络会话统计未到期的 VPN 租约。「已激活远控」统计全站已激活且未过期的会话，点击后直接查看这一范围。远程主机页的「本页会话」只统计当前页最多 50 台电脑上的未关闭、未过期会话。

网关显示待同步时先确认 helper 已启动，再检查策略版本和网络任务状态，可在概览页执行「重新同步」。

Linux helper 检测到网络任务退出后清理旧策略，退避重启并等待控制服务重新交付。持续恢复时检查 TUN、nftables、旁路由配置和 helper 日志。网关须同时满足运行中、策略已应用、未在恢复且修订号匹配。遇到 `gateway_apply_failed` 时先重新读取账号、授权与会话状态。数据库修改可能已经提交，服务会请求网关清空策略并回收受影响的新预留，避免直接重复创建资源。

管理员撤销会话或用户替换连接后，原客户端不会自行申请新租约。临时断网时可等待恢复。若租约已到期或会话已结束，确认授权后手动连接。遇到连接数上限时，先核对同账号的在线设备，确认可以中断其他连接后再选择替换。

系统 VPN 图标出现后仍需等待网关握手。持续协商或恢复时检查网关的最近收包和握手状态。部分对端不可达时，先看对应设备的直连或中继路径，再检查该主机的站点租约与授权。远控历史分别保留申请、策略允许、主机确认和实际生效的权限。独立直连在被控电脑本机授权，不进入站点审计。

证书可通过 `ng certificate --certificate <PEM> --key <PEM>` 导入；或 `ng acme --domain <域名> --email <邮箱> --agree-terms` 使用 DNS-01。内置 netgo-dns-hook 使用 `/etc/netgo/ddns.json` 的 Cloudflare ZoneID、Name 与 TokenFile，Name 必须等于证书域名。也可指定 `--dns-hook <绝对脚本路径>` 对接其他提供商；hook 接收 `present / cleanup`、记录名、TXT 值三个参数。首次签发后重启服务并导出站点。安装器创建每日 ACME timer，距到期超过 30 天时跳过签发；只有证书配置发生变化才重启服务。

```sh
sudo ng backup --output /path/to/backup.zip
sudo ng service stop
sudo ng restore --input /path/to/backup.zip --root /path/to/fresh-directory
```

备份包含一致性 SQLite 快照、配置、TLS 与远程 / WireGuard 密钥，以及已配置的 rathole、DDNS 凭据和 ACME 续期资料。ngv 备份保存 VPS 的四项配对文件。恢复必须使用新目录，恢复后配置中的路径重写到该目录；切换服务配置并检查文件属主后启动。旧数据库不兼容新 schema，不在旧数据库上覆盖安装。

更新时先备份、停止服务，运行新包安装脚本，再启动。卸载默认保留配置与业务数据；`uninstall --purge` 才删除配置目录，业务数据保留以便审查。账号创建为本地原子操作，重复请求可恢复相同初始密码，不再存在旧上游账号清理任务。

容器使用新的 Rust Dockerfile 构建，Compose 只包含 server、helper、可选 rathole 和 DDNS。预先初始化配置、设置 netgo UID 991 对数据的写权限和配置的读权限，创建 `/run/netgo`；在宿主机设置 `net.ipv4.ip_forward=1`。设置 NETGO_IMAGE 为镜像摘要后启动。容器、特权网络和各原生平台的真实环境验收需分别执行。

诊断显示存储、helper 策略、进程驻留内存、峰值和请求计数。外部可达性需从实际客户端验证并记录路径。建议由 systemd 或 Docker 轮转日志，避免在日志和截图中保留完整邀请、站点配置或密钥。

排查远控连接时，先核对站点租约、主机在线状态、观看授权和并发配额，再检查本机确认。「远程桌面 → 活动会话」按全站独立分页，不受主机搜索或翻页影响。等待接入或确认的申请也占用并发名额，可用状态筛选单独查看。停止当前会话会释放名额，若需阻止再次连接，请在「访问授权」中撤销对应授权。

共享电脑主动停止且站点收到通知后，刷新主机列表会显示「共享已关闭」。此时不能新建连接。停止共享不会撤销授权，重新开启后仍按授权的有效期和权限判断。若共享进程异常退出或断网导致通知未送达，服务端从最后一次心跳起满 15 秒判定为「主机失联」。
