use super::*;
use netgo_core::network::PeerHealth;
use std::collections::HashMap;

pub(super) fn path_label(path: &str) -> &'static str {
    match path {
        "direct" => "直连",
        "relay" => "中继",
        "gateway" => "经站点网关",
        "mixed" => "混合路径",
        _ => "路径待确认",
    }
}

pub(super) fn rate(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MiB/s", bytes as f64 / 1_048_576.)
    } else if bytes >= 1024 {
        format!("{:.1} KiB/s", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B/s")
    }
}

impl Workspace {
    pub(super) fn peer_label(&self, id: &str) -> String {
        let data = &self.site_status.data;
        if data.stats_stale {
            return "采样已过期".into();
        }
        let Some(peer) = data.peers.iter().find(|peer| peer.id == id) else {
            return "尚无路径样本".into();
        };
        Self::peer_path(peer)
    }

    fn peer_path(peer: &PeerHealth) -> String {
        if peer.path == "gateway" {
            return format!("{} · 经站点网关", peer.ip);
        }
        if !peer.reachable {
            return format!("{} · 等待握手", peer.ip);
        }
        let latency = peer
            .latency_ms
            .map(|ms| format!(" · {ms} ms"))
            .unwrap_or_default();
        format!("{} · {}{latency}", peer.ip, path_label(&peer.path))
    }

    pub(super) fn peer_panel(&self) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let data = &self.site_status.data;
        let names: HashMap<_, _> = self
            .inventory
            .hosts
            .iter()
            .map(|host| (host.id.as_str(), host.name.as_str()))
            .collect();
        self.panel()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("网络路径"))
            .child(if data.stats_stale {
                "采样已过期，等待网络恢复".into()
            } else {
                format!(
                    "↓ {}    ↑ {}    ·    {} / {} 个对端已握手",
                    rate(data.rx),
                    rate(data.tx),
                    data.peers.iter().filter(|p| p.reachable).count(),
                    data.peers.len()
                )
            })
            .children(data.peers.iter().map(|peer| {
                let name = if peer.gateway {
                    "站点网关"
                } else {
                    names.get(peer.id.as_str()).copied().unwrap_or("设备")
                };
                let path = if data.stats_stale {
                    "采样已过期".into()
                } else {
                    Self::peer_path(peer)
                };
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(name.to_owned())
                    .child(div().text_sm().text_color(rgb(muted)).child(path))
            }))
    }
}
