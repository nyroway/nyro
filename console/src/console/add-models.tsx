import { useId, useState } from "react";
import { Search } from "lucide-react";
import type { Resource } from "./api";
import type { Copy } from "./copy";
import { ProviderKeyForm } from "./provider-key-form";
import { ProviderTile } from "./provider-logo";
import { providerLabel, type ProviderOption } from "./resource-fields";
import { ResourceForm } from "./resource-form";

interface AddModelsProps {
  providers: ProviderOption[];
  models: Resource[];
  initialProviderId?: string;
  busy: boolean;
  c: Copy;
  onConnect: (id: string, secret: string) => void;
  onAdd: (ids: string[]) => void;
  onCustom: (body: object) => void;
  onCancel: () => void;
  onClearError: () => void;
}

export function AddModels({ providers, models, initialProviderId, busy, c, onConnect, onAdd, onCustom, onCancel, onClearError }: AddModelsProps) {
  const baseId = useId();
  const [tab, setTab] = useState<"catalog" | "custom">("catalog");
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const existing = new Set(models.map(row => row.id));
  const pending = selected.filter(id => !existing.has(id));
  const [selectedProvider, setProviderId] = useState(initialProviderId ?? providers[0]?.id);
  const provider = providers.find(p => p.id === selectedProvider) ?? providers[0];
  const term = filter.trim().toLowerCase();
  const visible = providers.filter(p => !term || p.name.toLowerCase().includes(term) || p.id.includes(term));
  const groups = [
    { label: c.configured, items: visible.filter(p => p.credential) },
    { label: c.availableProviders, items: visible.filter(p => !p.credential) },
  ];
  function switchProvider(id: string) {
    setProviderId(id);
    onClearError();
  }
  function updateSelection(ids: string[], add: boolean) {
    const changes = new Set(ids);
    setSelected(previous => add ? [...new Set([...previous, ...ids])] : previous.filter(id => !changes.has(id)));
  }

  return (
    <>
      <div className="model-tabs" role="tablist" aria-label={c.addModels} onKeyDown={event => {
        if (busy || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
        event.preventDefault();
        const next = event.key === "Home" ? "catalog" : event.key === "End" ? "custom" : tab === "catalog" ? "custom" : "catalog";
        setTab(next);
        onClearError();
        document.getElementById(baseId + next)?.focus();
      }}>
        {(["catalog", "custom"] as const).map(key => (
          <button type="button" role="tab" id={baseId + key} key={key} aria-controls={baseId + key + "-panel"}
            data-initial-focus={key === "catalog" ? "" : undefined}
            aria-selected={tab === key} tabIndex={tab === key ? 0 : -1} disabled={busy}
            onClick={() => { setTab(key); onClearError(); }}>
            {key === "catalog" ? c.fromProvider : c.customEndpointTab}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={baseId + "catalog-panel"} aria-labelledby={baseId + "catalog"} hidden={tab !== "catalog"}>
        <div className="picker-grid">
          <div className="picker-providers">
            <label className="picker-search">
              <Search aria-hidden="true" />
              <input type="search" aria-label={c.filterProviders} placeholder={c.filterProviders} value={filter}
                onChange={event => setFilter(event.target.value)} />
            </label>
            {groups.map(({ label, items }) => items.length > 0 && (
              <div className="provider-options" key={label} role="group" aria-label={label}>
                <p>{label}</p>
                {items.map(p => {
                  const count = pending.filter(id => id.startsWith(p.id + "/")).length;
                  const label = providerLabel(p);
                  return (
                    <button type="button" key={p.id} className="p-opt" aria-label={label} title={label} aria-pressed={p.id === provider?.id} disabled={busy}
                      onClick={() => switchProvider(p.id)}>
                      <ProviderTile provider={p.id} kind={p.credential?.api_base ? "custom" : "model"} size="sm" /><span>{label}</span>
                      {count > 0
                        ? <small aria-label={c.selectedModels.replace("{n}", String(count))}>{count}</small>
                        : p.credential && <i aria-hidden="true" />}
                    </button>
                  );
                })}
              </div>
            ))}
            {!visible.length && <p className="picker-empty">{c.noResults}</p>}
          </div>
          <div className="mobile-provider resource-fields">
            <label>{c.provider}
              <select value={provider?.id ?? ""} disabled={busy} onChange={event => switchProvider(event.target.value)}>
                {providers.map(p => <option value={p.id} key={p.id}>{providerLabel(p)}</option>)}
              </select>
            </label>
          </div>
          {provider ? (
            <ProviderModels key={provider.id} provider={provider} existing={existing}
              selected={pending} busy={busy} c={c} onSelect={updateSelection} onConnect={key => onConnect(provider.id, key)} />
          ) : <p className="picker-empty">{c.noResources}</p>}
        </div>
        <footer className="modal-footer">
          <div className="selection-summary">
            <span aria-live="polite">{c.selectedModels.replace("{n}", String(pending.length))}</span>
            {pending.slice(0, 2).map(id => <small key={id} title={id}>{id.slice(id.indexOf("/") + 1)}</small>)}
          </div>
          <button type="button" className="button" disabled={busy} onClick={onCancel}>{c.cancel}</button>
          <button type="button" className="button primary" disabled={busy || !pending.length} onClick={() => onAdd(pending)}>
            {pending.length ? c.addSelection(pending.length) : c.addModels}
          </button>
        </footer>
      </div>
      <div role="tabpanel" id={baseId + "custom-panel"} aria-labelledby={baseId + "custom"} hidden={tab !== "custom"}>
        <ResourceForm kind="models" providers={providers} busy={busy} c={c} onSave={onCustom} cancel={onCancel} />
      </div>
    </>
  );
}

function ProviderModels({ provider, existing, selected, busy, c, onSelect, onConnect }: {
  provider: ProviderOption;
  existing: Set<string>;
  selected: string[];
  busy: boolean;
  c: Copy;
  onSelect: (ids: string[], add: boolean) => void;
  onConnect: (secret: string) => void;
}) {
  const [search, setSearch] = useState("");
  const configured = Boolean(provider.credential);
  const input = search.trim();
  const term = input.toLowerCase();
  const prefix = provider.id + "/";
  const picked = new Set(selected);
  const names = new Set(provider.catalog?.models ?? provider.addedModels);
  const manuallySelected = selected.filter(id => id.startsWith(prefix)).map(id => id.slice(prefix.length)).filter(name => !names.has(name));
  const matches = [...names, ...manuallySelected].filter(name => name.toLowerCase().includes(term));
  const unlisted = input && !names.has(input) && !manuallySelected.includes(input);
  const selectableIds = matches.map(name => prefix + name).filter(id => !existing.has(id));
  const allSelected = selectableIds.length > 0 && selectableIds.every(id => picked.has(id));

  function option(name: string, manual = false) {
    const id = prefix + name;
    const added = existing.has(id);
    return (
      <label className="model-option" key={id}>
        <input type="checkbox" checked={added || picked.has(id)} disabled={!configured || busy || added}
          onChange={event => onSelect([id], event.target.checked)} />
        <span>{manual ? c.useModelId(name) : name}</span>
        {added && <small>{c.alreadyAdded}</small>}
      </label>
    );
  }

  return (
    <section className="picker-models">
      <div className="picker-provider-head">
        <ProviderTile provider={provider.id} kind={provider.credential?.api_base ? "custom" : "model"} size="lg" />
        <div><h3>{provider.name}</h3><small>
          {provider.catalog ? c.modelsInCatalog(provider.catalog.models.length) : c.modelsAdded(provider.addedModels.length)}
          {provider.credential?.api_base && provider.name !== provider.id && ` · ${provider.id}`}
        </small></div>
        <span className={"chip " + (configured ? "ok" : "warn")}><i />{configured ? c.configured : c.needsKeyBadge}</span>
      </div>
      {!configured && <div className="picker-connect">
        <p>{c.connectProviderInline.replace("{name}", provider.name)}</p>
        <ProviderKeyForm c={c} busy={busy} onSave={onConnect} />
      </div>}
      <div className="model-search-row">
        <label className="picker-search">
          <Search aria-hidden="true" />
          <input type="search" aria-label={provider.catalog ? c.filterModelId : c.upstreamModelId}
            placeholder={provider.catalog ? c.filterModelId : c.upstreamModelId}
            value={search} onChange={event => setSearch(event.target.value)} spellCheck={false} />
        </label>
        {provider.catalog && (
          <button type="button" className="button sm" disabled={busy || !configured || !selectableIds.length}
            onClick={() => onSelect(selectableIds, !allSelected)}>{allSelected ? c.deselectAll : c.selectAll}</button>
        )}
      </div>
      <div className="picker-list">
        {matches.map(name => option(name, !names.has(name)))}
        {unlisted ? option(input, true) : !matches.length && <p className="picker-empty">{provider.catalog ? c.noResources : c.modelIdHint}</p>}
      </div>
    </section>
  );
}
