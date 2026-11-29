package node

import "path/filepath"

func (t terminal) releaseMenu() error {
	return t.menu("程序版本维护",
		menuItem{"1", "升级并保存一致性备份", func() error {
			if t.m.container() {
				image, err := t.text("GHCR 镜像（明确版本或摘要）", "")
				if err != nil {
					return err
				}
				output, err := t.text("加密备份输出路径（目录须存在）", "")
				if err != nil {
					return err
				}
				return t.m.ChangeContainer("container-upgrade", image, output)
			}
			source, err := t.text("已解压的程序发行目录", "")
			if err != nil {
				return err
			}
			digest, err := t.text("SHA256SUMS 的可信摘要", "")
			if err != nil {
				return err
			}
			output, err := t.text("加密备份输出路径", "")
			if err != nil {
				return err
			}
			return t.m.ChangeRelease("upgrade", source, digest, output, filepath.Join(t.m.etc(), "site.json"))
		}},
		menuItem{"2", "回滚上一版本", func() error {
			if t.m.container() {
				return t.m.ChangeContainer("container-rollback", "", "")
			}
			return t.m.ChangeRelease("rollback", "", "", "", filepath.Join(t.m.etc(), "site.json"))
		}})
}
