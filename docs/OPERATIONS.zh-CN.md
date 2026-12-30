# 部署与运维

NetGo 0.5.0 使用站点 API 4、数据库 schema 13、远控协议 10。首次部署使用全新数据目录。升级开发环境时先核对各包 `BUILDINFO.json` 的提交和版本，停止旧服务并单独保留原配置、密钥和数据库快照。站点、helper、中继、后台服务与客户端应配套更新。旧 schema 不提供就地迁移，旧备份只能配合对应版本恢复。

控制请求正文须在 5 秒内读完，每次最多 64 KiB。服务同时接纳最多 128 个控制请求、16 个阻塞业务任务，密码类任务最多 2 个。容量错误 `control_capacity_exceeded` 或 `authentication_capacity_exceeded` 返回 503 和 Retry-After，应短暂退避；正文读取超时返回 408。客户端断开不会撤回已经执行的写事务，重试前先查询实际状态，并继续使用已有的幂等操作键。

正常停止先等待 HTTP 请求排空，最多 10 秒，再回收上行、过期清理和网关。包括运行时回收在内，退出等待预算合计最多约 19 秒；systemd 的停止期限应覆盖该预算。检查退出日志中的超时告警，确认 helper 已回收策略，不能将进程退出视为未完成写入已回滚。

## 安装站点

Linux 站点包含 netgo-server、netgo-helper、netgoctl、netgo-ddns 和 netgo-dns-hook。需要 systemd、iproute2、nftables 与可用的 /dev/net/tun。从新构建包运行 `sudo sh install-server.sh`，然后运行 `sudo ng` 进入配置菜单。HTTP 服务以 netgo 用户运行，helper 以特权身份运行；配置、密钥与数据库分离，数据在 `/var/lib/netgo`，配置在 `/etc/netgo`，helper socket 在 `/run/netgo`。

启动前由管理员明确启用 IPv4 转发：`sudo sysctl -w net.ipv4.ip_forward=1`，并按发行版网络配置方式持久化。helper 检查该前置条件，不修改或恢复宿主机共享的 sysctl，避免影响其他 VPN 或容器服务。

```sh
sudo ng init --host 192.168.1.10 --lan-interface eth0 --lan-cidr 192.168.1.0/24
sudo ng admin --alias admin
sudo ng service start
sudo ng export --output /path/to/netgo-site.json
sudo ng doctor
```

## 默认端口

| 接收端 | 协议与端口 | 用途 |
| --- | --- | --- |
| 站点 | TCP 10443、UDP 18500 | HTTPS 管理与控制、WireGuard 网关 |
| 共享桌面 | TCP 29990、TCP 29991 | 前者供站点内授权访问，后者供独立直连 |
| VPS | TCP 27000 | 站点发起的双向 TLS 上行，建议限制来源 |
| VPS | TCP 24443、TCP 28443 | 分别接收站点 HTTPS 和客户端中继连接 |
| VPS | TCP 443 | 选择 `--shared443` 时替代 24443 和 28443，两种流量按 TLS ALPN 分发 |
| VPS | UDP 3478 | STUN 地址探测 |

按实际路径开放入站规则。共用 443 仍需上行端口和 STUN。VPS 地址必须能在中继主机上绑定，443 不能同时被其他服务占用。

独立直连使用共享电脑的 TCP 29991。两端先确认路由可达，入站规则仅允许需要连接的来源。多网卡时在「共享本机」填写对方可达的本机 IP 并重新复制邀请。邀请和本机授权分开处理，授权前核对设备。通过「偏好设置」撤销已记住的直连授权。站点授权用户的免确认选项仅影响站点共享。关闭主窗口收起到托盘并继续共享；Linux 或托盘不可用时最小化到任务栏。通过托盘或「偏好设置」启用当前用户登录启动。登录启动本身不授权远程设备，恢复直连共享仍需另行启用并保留有效可信授权。显式退出或停止共享才结束共享。

## 可选 VPS 配对

VPS 安装包只提供中继与 VPS 管理功能。默认配置位于 `/etc/netgo-vps/relay.json`，站点包的管理命令与 VPS 包按角色分别编译。使用各自安装脚本提供的入口，不能把两套二进制互换。

1. 在站点执行 `sudo ng pair --host <VPS_IP> --output /path/to/pair.zip`。共用 443 时加 `--shared443`。输出必须是新文件。站点保留 `uplink.json`，同时更新 `site.json` 的候选地址、证书和修订号。
2. 经可信渠道把配对包交给 VPS 管理员。ZIP 仅含 `relay.json`、`tls.crt`、`tls.key`，包含私钥。不要发给客户端，也不要把站点上行私钥复制到 VPS。
3. 在 VPS 解压对应版本的发布包，运行 `sudo sh install-vps.sh`、`sudo ngv import-vps --input /path/to/pair.zip`，再运行 `sudo ngv service restart`。
4. 在站点运行 `sudo ng service restart` 和 `sudo ng export --output /path/to/new-site.json`。让客户端核对新配置并重新导入。重新配对时一并更新两端，旧凭据不能与新配置混用。

上行使用双向认证的 TLS 1.3 和 HTTP/2 CONNECT，只连接站点的控制服务和 WireGuard 网关。中继断开后站点按 1 至 30 秒退避重试。排查时分别查看 `journalctl -u netgo-server` 和 `journalctl -u netgo-relay`，先确认 TCP 27000 的可达性、系统时间和配对身份，再检查客户端入口。

当前每个站点最多配置一个中继；多个中继的导入会被拒绝，不提供仅客户端切换而站点上行未切换的伪容灾。

## 网络与会话

互联网出口通过 `ng bypass --gateway <LAN 网关> --dns <地址>` 配置，再创建并授权 internet 资源。helper 管理专用策略表，nftables 只允许有租约的资源。客户端重新连接取得最新授权。

helper 在整个运行期独占 `/run/netgo/gateway.lock`。nft `inet netgo` 表内的 `ownership` 链记录站点身份，IPv4 策略规则使用优先级 18500、表 51820 与 protocol 248。启动前检查冲突，不覆盖其他程序或无标记旧规则。遇到 ownership conflict 时，先检查 `nft list table inet netgo`、`ip -4 route show table 51820` 和 `ip -4 rule show`，确认来源后手动迁移冲突配置；不要直接清空整台机器的防火墙。

普通清空策略保留拒绝规则；正常退出和 SIGTERM 则先拒绝流量、停止 TUN，再清理已确认属于本站的规则、路由和 nft 表。部分启动失败执行回滚，清理失败保留标记供下次重试。helper 停止后可运行 `sudo netgo-helper --config /etc/netgo/site.json --cleanup` 重试清理，重复执行安全；卸载也先停止服务并执行同样的清理，失败会保留配置和程序供排查。

默认安装、helper 启动、手动清理与卸载统一解析 `netgo` 服务账号的 UID，不以通常属于 root 的配置文件属主推断 socket 属主。自定义部署使用 `--allow-uid <服务UID>` 时，运行和手动清理必须传入同一个 UID；默认卸载面向安装器创建的 `netgo` 账号。清理仍拒绝普通文件、符号链接、其他属主的 socket 及活动监听器。

管理台的已登记设备只统计客户端终端，浏览器登录不占用设备配额。有效网络会话统计未到期的 VPN 租约。「已激活远控」统计全站已激活且未过期的会话，点击后直接查看这一范围。远程主机页的「本页会话」只统计当前页最多 50 台电脑上的未关闭、未过期会话。

网关显示待同步时先确认 helper 已启动，再检查策略版本和网络任务状态，可在概览页执行「重新同步」。

Linux helper 检测到网络任务退出后清理旧策略，退避重启并等待控制服务重新交付。持续恢复时检查 TUN、nftables、旁路由配置和 helper 日志。网关须同时满足运行中、策略已应用、未在恢复且修订号匹配。遇到 `gateway_apply_failed` 时先重新读取账号、授权与会话状态。数据库修改可能已经提交，服务会请求网关清空策略并回收受影响的新预留，避免直接重复创建资源。

管理员撤销会话或用户替换连接后，原客户端不会自行申请新租约。临时断网时可等待恢复。若租约已到期或会话已结束，确认授权后手动连接。遇到连接数上限时，先核对同账号的在线设备，确认可以中断其他连接后再选择替换。

系统 VPN 图标出现后仍需等待网关握手。持续协商或恢复时检查网关的最近收包和握手状态。部分对端不可达时，先看对应设备的直连或中继路径，再检查该主机的站点租约与授权。远控历史分别保留申请、策略允许、主机确认和实际生效的权限。独立直连在被控电脑本机授权，不进入站点审计。

桌面原生网络清理失败时显示「连接清理未完成」，保留尚未完成的路由 / DNS 清理及设备所有权。再次断开或连接前先重试清理，成功的清理项不会重复执行。不要把会话已结束理解为系统网络设置已经恢复，也不要通过清空整机路由或 DNS 配置处理该提示。

## 证书与备份

证书可通过 `ng certificate --certificate <PEM> --key <PEM>` 导入；或 `ng acme --domain <域名> --email <邮箱> --agree-terms` 使用 DNS-01。内置 netgo-dns-hook 使用 `/etc/netgo/ddns.json` 的 Cloudflare ZoneID、Name 与 TokenFile，Name 必须等于证书域名。也可指定 `--dns-hook <绝对脚本路径>` 对接其他提供商；hook 接收 `present / cleanup`、记录名、TXT 值三个参数。每次 hook 执行含进程输入输出最多 60 秒，超时终止并回收子进程；清理失败记录日志。首次签发后重启服务并导出站点。安装器创建每日 ACME timer，仅在域名、签发环境和证书内容均与上次成功签发一致、私钥匹配，且距到期超过 30 天时跳过签发；只有证书配置发生变化才重启服务。`--staging` 仅用于测试，证书不受公共客户端信任；切换到正式环境会重新签发，签发失败保留原续期设置。

DDNS 的 A / AAAA 探测分别使用 IPv4 / IPv6 出口，AAAA 默认使用仅支持 IPv6 的探测端点。发布策略仅接受普通公网 WAN 地址，拒绝内网、CGNAT、基准测试、文档、保留地址及 IPv6 特殊协议和过渡地址段；IPv6 限于 2000::/3 内的普通全球单播地址。这是保守的地址分类，不保证外网实际可达。WAN 地址文件与探测响应最多 128 字节，Cloudflare JSON 响应另设 1 MiB 上限；地址无效、探测或提供商请求失败时保留原记录。

```sh
sudo ng backup --output /path/to/backup.zip
sudo ng service stop
sudo ng restore --input /path/to/backup.zip --root /path/to/fresh-directory
```

备份包含一致性 SQLite 快照、配置、TLS 与远程 / WireGuard 密钥，以及已配置的上行身份、DDNS 凭据和 ACME 续期资料。ngv 备份保存 VPS 的三项配对文件。导入和恢复在暂存目录校验文件、身份和密钥。将备份放在仅管理员可读的位置。恢复必须使用新目录，恢复后配置中的路径重写到该目录；切换服务配置并检查文件属主后启动。旧数据库不兼容新 schema，不在旧数据库上覆盖安装。

更新时先备份、停止服务，运行新包安装脚本，再启动。卸载默认保留配置与业务数据；`uninstall --purge` 才删除配置目录，业务数据保留以便审查。账号创建为本地原子操作，重复请求可恢复相同初始密码，不再存在旧上游账号清理任务。

## 容器与诊断

容器使用 [Dockerfile](../deploy/container/Dockerfile) 构建，[Compose](../deploy/container/compose.yml) 包含 server、helper 和可选 DDNS。预先初始化配置、设置 netgo UID 991 对数据的写权限和配置的读权限，创建 `/run/netgo`；在宿主机设置 `net.ipv4.ip_forward=1`。设置 NETGO_IMAGE 为镜像摘要后启动。容器、特权网络和各原生平台的真实环境验收需分别执行。

诊断显示存储、helper 策略、进程驻留内存、峰值和请求计数。外部可达性需从实际客户端验证并记录路径。建议由 systemd 或 Docker 轮转日志，避免在日志和截图中保留完整邀请、站点配置或密钥。

排查远控连接时，先核对站点租约、主机在线状态、观看授权和并发配额，再检查本机确认。「远程桌面 → 活动会话」按全站独立分页，不受主机搜索或翻页影响。等待接入或确认的申请也占用并发名额，可用状态筛选单独查看。停止当前会话会释放名额，若需阻止再次连接，请在「访问授权」中撤销对应授权。

共享电脑主动停止且站点收到通知后，刷新主机列表会显示「共享已关闭」。此时不能新建连接。停止共享不会撤销授权，重新开启后仍按授权的有效期和权限判断。若共享进程异常退出或断网导致通知未送达，服务端从最后一次心跳起满 15 秒判定为「主机失联」。
