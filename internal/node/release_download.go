package node

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"time"
)

// Metadata and artifacts share transport/redirect rules, with separate total
// deadlines that also cover reading the response body.
var releaseHTTP = &http.Client{CheckRedirect: func(r *http.Request, via []*http.Request) error {
	if r.URL.Scheme != "https" || len(via) > 5 {
		return errors.New("下载重定向不安全")
	}
	return nil
}}

func releaseRequest(ctx context.Context, endpoint string) (*http.Response, error) {
	if !strings.HasPrefix(endpoint, "https://") {
		return nil, errors.New("下载地址必须是 HTTPS")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint, nil)
	if err != nil {
		return nil, err
	}
	return releaseHTTP.Do(req)
}

func (m Manager) releasePackage(version string) (source string, cleanup func(), result error) {
	if version != "latest" && !regexp.MustCompile(`^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?(\+[A-Za-z0-9.-]+)?$`).MatchString(version) {
		return "", nil, errors.New("无效版本号")
	}
	endpoint := "https://api.github.com/repos/sck03/NetGo/releases/latest"
	if version != "latest" {
		endpoint = "https://api.github.com/repos/sck03/NetGo/releases/tags/v" + version
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	response, err := releaseRequest(ctx, endpoint)
	if err != nil {
		return "", nil, err
	}
	defer response.Body.Close()
	if response.StatusCode != 200 {
		return "", nil, errors.New("尚无可下载 Release；可从 GitHub Actions 下载对应平台包并运行包内安装脚本")
	}
	var release struct {
		Tag    string `json:"tag_name"`
		Assets []struct {
			Name string `json:"name"`
			URL  string `json:"browser_download_url"`
		} `json:"assets"`
	}
	if err = json.NewDecoder(io.LimitReader(response.Body, 1<<20)).Decode(&release); err != nil {
		return "", nil, err
	}
	version = strings.TrimPrefix(release.Tag, "v")
	name := "NetGo-" + version + "-linux-" + runtime.GOARCH + ".zip"
	if m.Role == "vps" {
		name = "NetGo-" + version + "-vps-linux-" + runtime.GOARCH + ".zip"
	}
	urls := map[string]string{}
	for _, asset := range release.Assets {
		urls[asset.Name] = asset.URL
	}
	if urls[name] == "" || urls[name+".sha256"] == "" {
		return "", nil, errors.New("该 Release 缺少此平台的校验包")
	}
	temp, err := os.MkdirTemp("", "netgo-release-")
	if err != nil {
		return "", nil, err
	}
	defer os.RemoveAll(temp)
	sumFile := filepath.Join(temp, "SHA256SUMS")
	if err = download(urls[name+".sha256"], sumFile, 1<<20); err != nil {
		return "", nil, err
	}
	b, err := os.ReadFile(sumFile)
	if err != nil {
		return "", nil, err
	}
	expected := ""
	for _, line := range strings.Split(string(b), "\n") {
		fields := strings.Fields(line)
		if len(fields) == 2 && fields[1] == name {
			if expected != "" {
				return "", nil, errors.New("重复安装包摘要")
			}
			expected = fields[0]
		}
	}
	archive := filepath.Join(temp, name)
	if err = download(urls[name], archive, 512<<20); err != nil {
		return "", nil, err
	}
	return stagePackage(archive, expected)
}
func download(url, path string, max int64) error {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Minute)
	defer cancel()
	response, err := releaseRequest(ctx, url)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode != 200 {
		return fmt.Errorf("下载返回 HTTP %d", response.StatusCode)
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	defer file.Close()
	written, err := io.Copy(file, io.LimitReader(response.Body, max+1))
	if err != nil {
		return err
	}
	if written > max {
		return errors.New("下载文件过大")
	}
	return nil
}
