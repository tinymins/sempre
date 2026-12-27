import { useEffect, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { api, streamRequest } from '../../../lib/api'
import type {
  DnsEntryOption,
  DnsQueryTrace,
  DnsTraceFinding,
  DnsTraceReport,
} from '../../../lib/dnsTraceTypes'
import type { Session } from '../../../lib/types'

export function useDnsEntryOptions(session: Session | null) {
  return useQuery({
    queryKey: ['dns-trace', 'entries'],
    queryFn: () =>
      api<{ openwrt: boolean; entries: DnsEntryOption[] }>(
        session!,
        '/network/diagnostics/dns/entries',
      ),
    enabled: Boolean(session),
  })
}

export interface StandaloneDnsRun {
  running: boolean
  domain: string
  queries: DnsQueryTrace[]
  report?: DnsTraceReport
  error?: string
}

export function useStandaloneDnsTrace(session: Session | null, zh: boolean) {
  const [run, setRun] = useState<StandaloneDnsRun | null>(null)
  const controllerRef = useRef<AbortController | null>(null)
  useEffect(() => () => controllerRef.current?.abort(), [])

  const start = (params: {
    target: string
    entry: string
    customDns: string
    queryTypes: string[]
    compareEntries: boolean
  }) => {
    if (!session) return
    controllerRef.current?.abort()
    const controller = new AbortController()
    controllerRef.current = controller
    setRun({ running: true, domain: params.target, queries: [] })
    let terminal = false

    void (async () => {
      try {
        await streamRequest(
          session,
          '/network/diagnostics/dns/trace',
          {
            target: params.target,
            entry: params.entry,
            custom_dns: params.customDns,
            query_types: params.queryTypes,
            compare_entries: params.compareEntries,
          },
          (event, data) => {
            if (controller.signal.aborted || terminal) return
            if (event === 'dns-trace-started') {
              const d = data as { domain: string }
              setRun((cur) => (cur ? { ...cur, domain: d.domain } : cur))
            } else if (event === 'dns-trace-query') {
              const d = data as { query: DnsQueryTrace }
              setRun((cur) =>
                cur ? { ...cur, queries: [...cur.queries, d.query] } : cur,
              )
            } else if (event === 'dns-trace-completed') {
              const d = data as { report: DnsTraceReport }
              terminal = true
              setRun({
                running: false,
                domain: d.report.domain,
                queries: d.report.queries,
                report: d.report,
              })
            } else if (event === 'error') {
              terminal = true
              setRun((cur) =>
                cur
                  ? {
                      ...cur,
                      running: false,
                      error:
                        (data as { message?: string }).message ??
                        (zh ? 'DNS 调试失败' : 'DNS trace failed'),
                    }
                  : null,
              )
            }
          },
          controller.signal,
        )
      } catch (err) {
        if (!controller.signal.aborted) {
          setRun((cur) =>
            cur
              ? {
                  ...cur,
                  running: false,
                  error: err instanceof Error ? err.message : String(err),
                }
              : null,
          )
        }
      }
    })()
  }

  const stop = () => {
    controllerRef.current?.abort()
    setRun((cur) => (cur ? { ...cur, running: false } : null))
  }

  return { run, start, stop }
}

export interface LiveDnsCaptureRun {
  running: boolean
  durationSecs: number
  queries: DnsQueryTrace[]
  findings: DnsTraceFinding[]
  nftPacketsDelta?: number | null
  error?: string
}

export function useLiveClientDnsTrace(session: Session | null, zh: boolean) {
  const [run, setRun] = useState<LiveDnsCaptureRun | null>(null)
  const controllerRef = useRef<AbortController | null>(null)
  useEffect(() => () => controllerRef.current?.abort(), [])

  const start = (params: {
    clientIp: string
    domainFilter: string
    durationSecs: number
    captureDnsmasqLog: boolean
  }) => {
    if (!session) return
    controllerRef.current?.abort()
    const controller = new AbortController()
    controllerRef.current = controller
    setRun({
      running: true,
      durationSecs: params.durationSecs,
      queries: [],
      findings: [],
    })
    let terminal = false

    void (async () => {
      try {
        await streamRequest(
          session,
          '/network/diagnostics/dns/live',
          {
            client_ip: params.clientIp,
            domain_filter: params.domainFilter,
            duration_secs: params.durationSecs,
            capture_dnsmasq_log: params.captureDnsmasqLog,
          },
          (event, data) => {
            if (controller.signal.aborted || terminal) return
            if (event === 'live-query') {
              const q = data as DnsQueryTrace
              setRun((cur) => (cur ? { ...cur, queries: [q, ...cur.queries] } : cur))
            } else if (event === 'live-finding') {
              const f = data as DnsTraceFinding
              setRun((cur) => (cur ? { ...cur, findings: [f, ...cur.findings] } : cur))
            } else if (event === 'live-completed') {
              const d = data as { nft_redirected_packets_delta?: number | null }
              terminal = true
              setRun((cur) =>
                cur
                  ? {
                      ...cur,
                      running: false,
                      nftPacketsDelta: d.nft_redirected_packets_delta,
                    }
                  : null,
              )
            } else if (event === 'error') {
              terminal = true
              setRun((cur) =>
                cur
                  ? {
                      ...cur,
                      running: false,
                      error:
                        (data as { message?: string }).message ??
                        (zh ? '实时追踪中断' : 'Live capture failed'),
                    }
                  : null,
              )
            }
          },
          controller.signal,
        )
      } catch (err) {
        if (!controller.signal.aborted) {
          setRun((cur) =>
            cur
              ? {
                  ...cur,
                  running: false,
                  error: err instanceof Error ? err.message : String(err),
                }
              : null,
          )
        }
      }
    })()
  }

  const stop = () => {
    controllerRef.current?.abort()
    setRun((cur) => (cur ? { ...cur, running: false } : null))
  }

  return { run, start, stop }
}
