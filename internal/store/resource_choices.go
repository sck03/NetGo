package store

import (
	"context"
	"errors"
	"strings"
)

type ResourceChoice struct {
	ID      string `json:"id"`
	Name    string `json:"name"`
	CIDR    string `json:"cidr"`
	Enabled bool   `json:"enabled"`
}

type ResourceChoices struct {
	Resources []ResourceChoice `json:"resources"`
	NextAfter string           `json:"next_after"`
}

func (s *Store) ResourceChoices(ctx context.Context, after, search string) (ResourceChoices, error) {
	page := ResourceChoices{Resources: []ResourceChoice{}}
	if !validSearch(after, search) {
		return page, errors.New("invalid_resource_page")
	}
	rows, err := s.reader.QueryContext(ctx, `SELECT id, json_extract(data,'$.name'),
		json_extract(data,'$.cidr'), json_extract(data,'$.enabled')
		FROM resources WHERE id>? AND instr(lower(json_extract(data,'$.name')||' '||json_extract(data,'$.cidr')),lower(?))>0
		ORDER BY id LIMIT ?`, after, strings.TrimSpace(search), adminPageSize+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	for rows.Next() {
		if len(page.Resources) == adminPageSize {
			page.NextAfter = page.Resources[adminPageSize-1].ID
			break
		}
		var r ResourceChoice
		if err := rows.Scan(&r.ID, &r.Name, &r.CIDR, &r.Enabled); err != nil {
			return page, err
		}
		page.Resources = append(page.Resources, r)
	}
	return page, rows.Err()
}
