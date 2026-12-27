import { Checkbox, Collapse, CodeEditor, Input, InputNumber, Select, Switch } from "@acme/components";
import { DnsSharedConfigSchema, updateDnsField, type DnsSharedConfig } from "./dns-model";
import { readJsoncObject, objectAt } from "./jsonc";
import type React from "react";
import { useMemo } from "react";
import { useEditorI18n as useTranslation } from "./i18n";
import { FakeIpRangeInput, type CheckFakeIpRange } from "./FakeIpRangeInput";
import { useEditorLayout } from './layout';

export interface SystemDnsListenHostOption {
  value: string;
  label: string;
}

export interface DnsConfigEditorProps {
  value?: string;
  defaults?: string;
  onChange?: (value: string) => void;
  readOnly?: boolean;
  features?: string[];
  checkFakeIpRange?: CheckFakeIpRange;
  onUseRecommendedRange?: (field: "fakeipIpv4Range" | "fakeipIpv6Range", range: string) => void;
  systemDnsListenHostOptions?: SystemDnsListenHostOption[];
}

export const DnsEditor = ({ value, onChange, readOnly, features, checkFakeIpRange, onUseRecommendedRange, systemDnsListenHostOptions = [], defaults = "" }: DnsConfigEditorProps) => {
  const { t } = useTranslation();
  const page = useEditorLayout() === 'page';
  const current = readJsoncObject(value);
  const base = readJsoncObject(defaults);
  const shared = current.object ? objectAt(current.object, "shared") : {};
  const defaultShared = base.object ? objectAt(base.object, "shared") : {};
  const invalid = current.error || !DnsSharedConfigSchema.safeParse(shared).success || (current.object?.shared !== undefined && (current.object.shared === null || typeof current.object.shared !== "object" || Array.isArray(current.object.shared)));
  const merged = { ...defaultShared, ...(invalid ? {} : shared) } as Required<DnsSharedConfig>;
  const change = (field: keyof DnsSharedConfig, next: unknown) => {
    if (!readOnly && !invalid) onChange?.(updateDnsField(value, field, next ?? undefined));
  };
  const hasOverrides = current.object?.overrides !== undefined;
  const hasAdditionalFields = Object.keys(shared).some((field) => !(field in DnsSharedConfigSchema.shape))
    || Object.keys(current.object ?? {}).some((field) => field !== "shared" && field !== "overrides");
  return <div className="space-y-4">
    {invalid ? <p role="alert" className="text-sm text-red-600">{t("editor.invalidObject")}</p> : null}
    <SharedForm merged={merged} readOnly={readOnly || invalid} features={features} checkFakeIpRange={checkFakeIpRange} onUseRecommendedRange={invalid ? undefined : onUseRecommendedRange} systemDnsListenHostOptions={systemDnsListenHostOptions} onFieldChange={change} />
    {hasOverrides ? <p className="text-xs text-[var(--muted)]">{t("dns.fallbackHint")}</p> : null}
    {hasOverrides || hasAdditionalFields || invalid ? <Collapse items={[{ key: 'document', label: t('filter.advanced'), children: <CodeEditor ariaLabel={t('editor.tabDns')} value={value ?? ''} readOnly={readOnly} onChange={onChange} height={320} appearance={page ? 'plain' : 'panel'} /> }]} /> : null}
  </div>;
};

interface SharedFormProps {
  merged: Required<DnsSharedConfig>;
  readOnly?: boolean;
  features?: string[];
  checkFakeIpRange?: CheckFakeIpRange;
  onUseRecommendedRange?: (field: "fakeipIpv4Range" | "fakeipIpv6Range", range: string) => void;
  systemDnsListenHostOptions: SystemDnsListenHostOption[];
  onFieldChange: (field: keyof DnsSharedConfig, value: unknown) => void;
}

const SharedForm = ({ merged, readOnly, features, checkFakeIpRange, onUseRecommendedRange, systemDnsListenHostOptions, onFieldChange }: SharedFormProps) => {
  const { t } = useTranslation();
  const disabled = readOnly ?? false;
  const supported = { has: (feature: string) => features ? features.includes(feature) : feature !== "dns.system_takeover" };
  const listenHostOptions = useMemo(() => {
    const seen = new Set<string>();
    const result = [
      { value: "127.0.0.1", label: "127.0.0.1" },
      { value: "0.0.0.0", label: "0.0.0.0" },
      ...systemDnsListenHostOptions,
    ].filter((option) => {
      if (seen.has(option.value)) return false;
      seen.add(option.value);
      return true;
    });
    const wildcard = (merged.systemDnsListenHosts ?? []).includes("0.0.0.0");
    return result.map((option) => ({ ...option, disabled: wildcard && option.value !== "0.0.0.0" }));
  }, [merged.systemDnsListenHosts, systemDnsListenHostOptions]);
  const handleListenHostsChange = (values: Array<string | number>) => {
    const hosts = values.map(String);
    if (hosts.includes("0.0.0.0")) {
      onFieldChange("systemDnsListenHosts", ["0.0.0.0"]);
      return;
    }
    onFieldChange("systemDnsListenHosts", hosts.length > 0 ? hosts : ["127.0.0.1"]);
  };
  return (
    <div className="space-y-4">
      {supported.has("dns.local_upstream") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsLocalSection")} />
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {supported.has("dns.local_transport") ? <FieldRow label={t("proxy.form.dnsLocalTransport")}><Select value={merged.localDnsTransport} disabled={disabled} options={[{ value: "udp", label: "UDP" }, { value: "tls", label: "TLS" }, { value: "system", label: t("proxy.form.dnsLocalTransportSystem") }]} onChange={(next) => onFieldChange("localDnsTransport", next)} /></FieldRow> : null}
            {merged.localDnsTransport !== "system" ? <FieldRow label={t("proxy.form.dnsLocalDns")}><Input value={merged.localDns} disabled={disabled} onChange={(event) => onFieldChange("localDns", event.target.value)} /></FieldRow> : null}
            {merged.localDnsTransport !== "system" ? <FieldRow label={t("proxy.form.dnsLocalDnsPort")}><InputNumber className="w-full" min={1} max={65535} value={merged.localDnsPort} disabled={disabled} onChange={(next) => onFieldChange("localDnsPort", next)} /></FieldRow> : null}
            {merged.localDnsTransport === "tls" ? <FieldRow label={t("proxy.form.dnsServerName")}><Input value={merged.localServerName} disabled={disabled} onChange={(event) => onFieldChange("localServerName", event.target.value)} /></FieldRow> : null}
          </div>
        </>
      ) : null}

      {supported.has("dns.bootstrap_upstream") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsBootstrapSection")} />
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            <FieldRow label={t("proxy.form.dnsBootstrapDns")}><Input value={merged.bootstrapDns} disabled={disabled} onChange={(event) => onFieldChange("bootstrapDns", event.target.value)} /></FieldRow>
            {supported.has("dns.bootstrap_port") ? <FieldRow label={t("proxy.form.dnsPort")}><InputNumber className="w-full" min={1} max={65535} value={merged.bootstrapDnsPort} disabled={disabled} onChange={(next) => onFieldChange("bootstrapDnsPort", next)} /></FieldRow> : null}
            {supported.has("dns.bootstrap_server_name") ? <FieldRow label={t("proxy.form.dnsServerName")} span2><Input value={merged.bootstrapServerName} disabled={disabled} onChange={(event) => onFieldChange("bootstrapServerName", event.target.value)} /></FieldRow> : null}
          </div>
        </>
      ) : null}

      {supported.has("dns.remote_upstream") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsRemoteSection")} />
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            <FieldRow label={t("proxy.form.dnsRemoteDns")}><Input value={merged.remoteDns} disabled={disabled} onChange={(event) => onFieldChange("remoteDns", event.target.value)} /></FieldRow>
			{supported.has("dns.remote_port") ? <FieldRow label={t("proxy.form.dnsPort")}><InputNumber className="w-full" min={1} max={65535} value={merged.remoteDnsPort} disabled={disabled} onChange={(next) => onFieldChange("remoteDnsPort", next)} /></FieldRow> : null}
            {supported.has("dns.remote_server_name") ? <FieldRow label={t("proxy.form.dnsServerName")}><Input value={merged.remoteServerName} disabled={disabled} onChange={(event) => onFieldChange("remoteServerName", event.target.value)} /></FieldRow> : null}
            {supported.has("dns.remote_detour") ? <FieldRow label={t("proxy.form.dnsRemoteDetour")}><Input value={merged.remoteDetour} disabled={disabled} onChange={(event) => onFieldChange("remoteDetour", event.target.value)} /></FieldRow> : null}
          </div>
        </>
      ) : null}

      {supported.has("dns.fake_ip") ? (
        <>
          <SectionTitle title="FakeIP" />
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            <FieldRow label={t("proxy.form.dnsFakeipEnabled")}><Switch size="small" checked={!supported.has("dns.remote_upstream") ? true : merged.fakeipEnabled} disabled={disabled || !supported.has("dns.remote_upstream")} onChange={(next) => onFieldChange("fakeipEnabled", next)} /></FieldRow>
            <FieldRow label={t("proxy.form.dnsFakeipTtl")}><InputNumber className="w-full" min={0} value={merged.fakeipTtl} disabled={disabled} onChange={(next) => onFieldChange("fakeipTtl", next)} /></FieldRow>
            <FieldRow label={t("proxy.form.dnsFakeipIpv4Range")}><FakeIpRangeInput label={t("proxy.form.dnsFakeipIpv4Range")} value={merged.fakeipIpv4Range} enabled={!supported.has("dns.remote_upstream") || merged.fakeipEnabled !== false} disabled={disabled} check={checkFakeIpRange} onApplyRecommendation={onUseRecommendedRange ? next => onUseRecommendedRange("fakeipIpv4Range", next) : undefined} onChange={next => onFieldChange("fakeipIpv4Range", next)} /></FieldRow>
            <FieldRow label={t("proxy.form.dnsFakeipIpv6Range")}><FakeIpRangeInput label={t("proxy.form.dnsFakeipIpv6Range")} value={merged.fakeipIpv6Range} enabled={!supported.has("dns.remote_upstream") || merged.fakeipEnabled !== false} disabled={disabled} check={checkFakeIpRange} onApplyRecommendation={onUseRecommendedRange ? next => onUseRecommendedRange("fakeipIpv6Range", next) : undefined} onChange={next => onFieldChange("fakeipIpv6Range", next)} /></FieldRow>
          </div>
        </>
      ) : null}

      {supported.has("dns.reject_https") || supported.has("dns.split") || supported.has("dns.prefer_ipv4") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsDnsRules")} />
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {supported.has("dns.reject_https") ? <FieldRow label={t("proxy.form.dnsRejectHttps")}><Switch size="small" checked={merged.rejectHttps} disabled={disabled} onChange={(next) => onFieldChange("rejectHttps", next)} /></FieldRow> : null}
            {supported.has("dns.split") ? <FieldRow label={t("proxy.form.dnsCnDomainLocalDns")}><Switch size="small" checked={merged.cnDomainLocalDns} disabled={disabled} onChange={(next) => onFieldChange("cnDomainLocalDns", next)} /></FieldRow> : null}
            {supported.has("dns.geo_sources") ? <FieldRow label={t("proxy.form.dnsCnIpLocalDns")}><Switch size="small" checked={merged.cnIpLocalDns} disabled={disabled} onChange={(next) => onFieldChange("cnIpLocalDns", next)} /></FieldRow> : null}
            {supported.has("dns.geo_sources") ? <FieldRow label={t("proxy.form.dnsExcludeHkFromCnIp")}><Switch size="small" checked={merged.excludeHkFromCnIp} disabled={disabled || !merged.cnIpLocalDns} onChange={(next) => onFieldChange("excludeHkFromCnIp", next)} /></FieldRow> : null}
            {supported.has("dns.prefer_ipv4") ? <FieldRow label={t("proxy.form.dnsPreferIpv4")}><Switch size="small" checked={merged.preferIpv4} disabled={disabled} onChange={(next) => onFieldChange("preferIpv4", next)} /></FieldRow> : null}
          </div>
        </>
      ) : null}

      {supported.has("dns.geo_sources") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsGeoSourcesSection")} />
          <GeoSourceFields label={t("proxy.form.dnsCnDomainRuleSet")} enabled={merged.cnDomainRuleSetEnabled} url={merged.cnDomainRuleSetUrl} detour={merged.cnDomainRuleSetDetour} disabled={disabled} onEnabledChange={(next) => onFieldChange("cnDomainRuleSetEnabled", next)} onUrlChange={(next) => onFieldChange("cnDomainRuleSetUrl", next)} onDetourChange={(next) => onFieldChange("cnDomainRuleSetDetour", next)} />
          <GeoSourceFields label={t("proxy.form.dnsCnIpRuleSet")} enabled={merged.cnIpRuleSetEnabled} url={merged.cnIpRuleSetUrl} detour={merged.cnIpRuleSetDetour} disabled={disabled} onEnabledChange={(next) => onFieldChange("cnIpRuleSetEnabled", next)} onUrlChange={(next) => onFieldChange("cnIpRuleSetUrl", next)} onDetourChange={(next) => onFieldChange("cnIpRuleSetDetour", next)} />
          <GeoSourceFields label={t("proxy.form.dnsHkIpRuleSet")} enabled={merged.hkIpRuleSetEnabled} url={merged.hkIpRuleSetUrl} detour={merged.hkIpRuleSetDetour} disabled={disabled} onEnabledChange={(next) => onFieldChange("hkIpRuleSetEnabled", next)} onUrlChange={(next) => onFieldChange("hkIpRuleSetUrl", next)} onDetourChange={(next) => onFieldChange("hkIpRuleSetDetour", next)} />
        </>
      ) : null}

      {supported.has("dns.system_takeover") ? (
        <>
          <SectionTitle title={t("proxy.form.dnsSystemSection")} />
          <p className="text-xs leading-5 text-gray-500 dark:text-gray-400">{t("proxy.form.dnsSystemDetail")}</p>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            <FieldRow label={t("proxy.form.dnsSystemTakeover")}><Switch size="small" checked={merged.systemDnsTakeoverEnabled} disabled={disabled} onChange={(next) => onFieldChange("systemDnsTakeoverEnabled", next)} /></FieldRow>
            <FieldRow label={t("proxy.form.dnsSystemListenPort")}><InputNumber className="w-full" min={1} max={65535} value={merged.systemDnsListenPort} disabled={disabled || !merged.systemDnsTakeoverEnabled} onChange={(next) => onFieldChange("systemDnsListenPort", next)} /></FieldRow>
            <FieldRow label={t("proxy.form.dnsSystemListenHosts")} span2><Checkbox.Group options={listenHostOptions} value={merged.systemDnsListenHosts ?? []} disabled={disabled || !merged.systemDnsTakeoverEnabled} onChange={handleListenHostsChange} /></FieldRow>
          </div>
        </>
      ) : null}
    </div>
  );
};

const GeoSourceFields = ({ label, enabled, url, detour, disabled, onEnabledChange, onUrlChange, onDetourChange }: { label: string; enabled: boolean; url: string; detour: string; disabled: boolean; onEnabledChange: (value: boolean) => void; onUrlChange: (value: string) => void; onDetourChange: (value: string) => void }) => {
  const { t } = useTranslation();
  return (
    <div className="space-y-3 rounded border border-gray-200 p-3 dark:border-gray-700">
      <FieldRow label={label}><Switch size="small" checked={enabled} disabled={disabled} onChange={onEnabledChange} /></FieldRow>
      <FieldRow label={t("proxy.form.dnsGeoSourceUrl")}><Input value={url} disabled={disabled || !enabled} onChange={(event) => onUrlChange(event.target.value)} /></FieldRow>
      <FieldRow label={t("proxy.form.dnsGeoSourceDetour")}><Input value={detour} disabled={disabled || !enabled} onChange={(event) => onDetourChange(event.target.value)} /></FieldRow>
    </div>
  );
};

const SectionTitle = ({ title }: { title: string }) => <span className="block pt-1 text-xs font-semibold text-gray-500 dark:text-gray-400">{title}</span>;

const FieldRow = ({ label, children, span2 }: { label: string; children: React.ReactNode; span2?: boolean }) => (
  <div className={`flex min-w-0 items-center gap-2 ${span2 ? "md:col-span-2" : ""}`}>
    <span className="min-w-28 shrink-0 text-right text-xs text-gray-600 dark:text-gray-400">{label}</span>
    <div className="min-w-0 flex-1">{children}</div>
  </div>
);
