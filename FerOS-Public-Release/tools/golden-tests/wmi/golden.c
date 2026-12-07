// Gera vetores "dourados" do WMI-TLV/HTT com as structs REAIS do ath10k (Linux 6.12), para conferir os codificadores Rust.
#include "stub.h"
#include <string.h>
#include "wmi_ni.h"
#include "wmitlv_ni.h"
#include "abi.h"
static u8 buf[8192]; static size_t n;
static void *put_tlv(u16 tag, size_t len) { struct wmi_tlv *t = (void*)(buf + n); t->tag = tag; t->len = len; n += sizeof(*t); void *v = buf + n; n += len; return v; }
static void dump(const char *name) { printf("pub const %s: &[u8] = &[", name); for (size_t i = 0; i < n; i++) printf("%s%u", i ? "," : "", buf[i]); printf("];\n"); n = 0; memset(buf, 0, sizeof buf); }
static void c(const char *name, long long v) { printf("pub const %s: u64 = %lld;\n", name, v); }
static const u8 MAC[6] = {0x00,0x0e,0x8e,0x12,0x34,0x56};
static const u8 BSS[6] = {0xa0,0xb1,0xc2,0xd3,0xe4,0xf5};
static void put_channel(struct wmi_channel *ch, u32 freq, u32 mode, int passive, int radar, u8 maxp, u8 regp) {
	u32 flags = 0; memset(ch, 0, sizeof *ch);
	if (passive) flags |= WMI_CHAN_FLAG_PASSIVE;
	if (!passive) flags |= WMI_CHAN_FLAG_ADHOC_ALLOWED;
	flags |= WMI_CHAN_FLAG_ALLOW_HT; flags |= WMI_CHAN_FLAG_ALLOW_VHT; flags |= WMI_CHAN_FLAG_HT40_PLUS;
	if (radar) flags |= WMI_CHAN_FLAG_DFS;
	ch->band_center_freq2 = 0; ch->mhz = freq; ch->band_center_freq1 = freq;
	ch->min_power = 0; ch->max_power = maxp; ch->reg_power = regp; ch->antenna_max = 0; ch->max_tx_power = maxp;
	ch->mode = mode; ch->flags |= flags;
}
int main(void) {
	printf("// GERADO por tools/golden-tests/wmi/golden.c com as structs do ath10k (Linux 6.12); nao editar.\n#![allow(dead_code)]\n");
	// tamanhos
	c("SZ_SVC_RDY_EV", sizeof(struct wmi_tlv_svc_rdy_ev)); c("SZ_HAL_REG", sizeof(struct hal_reg_capabilities));
	c("SZ_RDY_EV", sizeof(struct wmi_tlv_rdy_ev)); c("SZ_MGMT_RX_EV", sizeof(struct wmi_tlv_mgmt_rx_ev));
	c("SZ_SCAN_EV", sizeof(struct wmi_scan_event)); c("SZ_VDEV_START_RESP", sizeof(struct wmi_vdev_start_response_event));
	c("SZ_MEM_REQ", sizeof(struct wlan_host_mem_req)); c("SZ_RES_CFG", sizeof(struct wmi_tlv_resource_config));
	c("SZ_CHANNEL", sizeof(struct wmi_channel)); c("SZ_ROAM_EV", sizeof(struct wmi_tlv_roam_ev));
	// offsets dos eventos
	c("OFF_SVC_NUM_RF_CHAINS", offsetof(struct wmi_tlv_svc_rdy_ev, num_rf_chains));
	c("OFF_SVC_HT_CAP", offsetof(struct wmi_tlv_svc_rdy_ev, ht_cap_info));
	c("OFF_SVC_NUM_MEM_REQS", offsetof(struct wmi_tlv_svc_rdy_ev, num_mem_reqs));
	c("OFF_SVC_ABI0", offsetof(struct wmi_tlv_svc_rdy_ev, abi.abi_ver0));
	c("OFF_SVC_ABI_NS0", offsetof(struct wmi_tlv_svc_rdy_ev, abi.abi_ver_ns0));
	c("OFF_SVC_FW_BUILD", offsetof(struct wmi_tlv_svc_rdy_ev, fw_build_vers));
	c("OFF_REG_EEPROM_RD", offsetof(struct hal_reg_capabilities, eeprom_rd));
	c("OFF_MEMREQ_ID", offsetof(struct wlan_host_mem_req, req_id)); c("OFF_MEMREQ_UNIT", offsetof(struct wlan_host_mem_req, unit_size));
	c("OFF_MEMREQ_INFO", offsetof(struct wlan_host_mem_req, num_unit_info)); c("OFF_MEMREQ_UNITS", offsetof(struct wlan_host_mem_req, num_units));
	c("OFF_RDY_MAC", offsetof(struct wmi_tlv_rdy_ev, mac_addr)); c("OFF_RDY_STATUS", offsetof(struct wmi_tlv_rdy_ev, status));
	c("OFF_MGMT_CHANNEL", offsetof(struct wmi_tlv_mgmt_rx_ev, channel)); c("OFF_MGMT_SNR", offsetof(struct wmi_tlv_mgmt_rx_ev, snr));
	c("OFF_MGMT_BUF_LEN", offsetof(struct wmi_tlv_mgmt_rx_ev, buf_len)); c("OFF_MGMT_STATUS", offsetof(struct wmi_tlv_mgmt_rx_ev, status));
	c("OFF_SCAN_TYPE", offsetof(struct wmi_scan_event, event_type)); c("OFF_SCAN_REASON", offsetof(struct wmi_scan_event, reason));
	c("OFF_SCAN_FREQ", offsetof(struct wmi_scan_event, channel_freq)); c("OFF_SCAN_VDEV", offsetof(struct wmi_scan_event, vdev_id));
	c("OFF_VSR_VDEV", offsetof(struct wmi_vdev_start_response_event, vdev_id)); c("OFF_VSR_STATUS", offsetof(struct wmi_vdev_start_response_event, status));
	c("OFF_ROAM_REASON", offsetof(struct wmi_tlv_roam_ev, reason));
	// constantes
	c("ABI_VER0", WMI_TLV_ABI_VER0); c("ABI_VER1", WMI_TLV_ABI_VER1); c("ABI_NS0", WMI_TLV_ABI_VER_NS0); c("ABI_NS1", WMI_TLV_ABI_VER_NS1); c("ABI_NS2", WMI_TLV_ABI_VER_NS2); c("ABI_NS3", WMI_TLV_ABI_VER_NS3);
	c("TAG_SVC_RDY", WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT); c("TAG_HAL_REG", WMI_TLV_TAG_STRUCT_HAL_REG_CAPABILITIES);
	c("TAG_MEM_REQ", WMI_TLV_TAG_STRUCT_WLAN_HOST_MEM_REQ); c("TAG_RDY", WMI_TLV_TAG_STRUCT_READY_EVENT);
	c("TAG_MGMT_RX_HDR", WMI_TLV_TAG_STRUCT_MGMT_RX_HDR); c("TAG_SCAN_EV", WMI_TLV_TAG_STRUCT_SCAN_EVENT);
	c("TAG_VDEV_START_RESP", WMI_TLV_TAG_STRUCT_VDEV_START_RESPONSE_EVENT); c("TAG_KICKOUT", WMI_TLV_TAG_STRUCT_PEER_STA_KICKOUT_EVENT);
	c("TAG_ROAM", WMI_TLV_TAG_STRUCT_ROAM_EVENT); c("TAG_ARRAY_UINT32", WMI_TLV_TAG_ARRAY_UINT32); c("TAG_ARRAY_STRUCT", WMI_TLV_TAG_ARRAY_STRUCT); c("TAG_ARRAY_BYTE", WMI_TLV_TAG_ARRAY_BYTE);
	c("CMD_INIT", WMI_TLV_INIT_CMDID); c("CMD_START_SCAN", WMI_TLV_START_SCAN_CMDID); c("CMD_STOP_SCAN", WMI_TLV_STOP_SCAN_CMDID); c("CMD_SCAN_CHAN_LIST", WMI_TLV_SCAN_CHAN_LIST_CMDID);
	c("CMD_PDEV_SET_PARAM", WMI_TLV_PDEV_SET_PARAM_CMDID); c("CMD_VDEV_CREATE", WMI_TLV_VDEV_CREATE_CMDID); c("CMD_VDEV_DELETE", WMI_TLV_VDEV_DELETE_CMDID);
	c("CMD_VDEV_START", WMI_TLV_VDEV_START_REQUEST_CMDID); c("CMD_VDEV_UP", WMI_TLV_VDEV_UP_CMDID); c("CMD_VDEV_STOP", WMI_TLV_VDEV_STOP_CMDID); c("CMD_VDEV_DOWN", WMI_TLV_VDEV_DOWN_CMDID);
	c("CMD_VDEV_SET_PARAM", WMI_TLV_VDEV_SET_PARAM_CMDID); c("CMD_VDEV_INSTALL_KEY", WMI_TLV_VDEV_INSTALL_KEY_CMDID); c("CMD_PEER_CREATE", WMI_TLV_PEER_CREATE_CMDID);
	c("CMD_PEER_DELETE", WMI_TLV_PEER_DELETE_CMDID); c("CMD_PEER_SET_PARAM", WMI_TLV_PEER_SET_PARAM_CMDID); c("CMD_PEER_ASSOC", WMI_TLV_PEER_ASSOC_CMDID); c("CMD_STA_PS_PARAM", WMI_TLV_STA_POWERSAVE_PARAM_CMDID);
	c("CMD_ECHO", WMI_TLV_ECHO_CMDID);
	c("EV_SERVICE_READY", WMI_TLV_SERVICE_READY_EVENTID); c("EV_READY", WMI_TLV_READY_EVENTID); c("EV_SCAN", WMI_TLV_SCAN_EVENTID); c("EV_MGMT_RX", WMI_TLV_MGMT_RX_EVENTID);
	c("EV_VDEV_START_RESP", WMI_TLV_VDEV_START_RESP_EVENTID); c("EV_VDEV_STOPPED", WMI_TLV_VDEV_STOPPED_EVENTID); c("EV_PEER_KICKOUT", WMI_TLV_PEER_STA_KICKOUT_EVENTID);
	c("EV_ROAM", WMI_TLV_ROAM_EVENTID); c("EV_ECHO", WMI_TLV_ECHO_EVENTID); c("EV_PEER_DELETE_RESP", WMI_TLV_PEER_DELETE_RESP_EVENTID);
	c("PEER_PARAM_AUTHORIZE", WMI_TLV_PEER_AUTHORIZE); c("PEER_PARAM_DUMMY_VAR", WMI_TLV_PEER_DUMMY_VAR);
	c("PEER_FLAG_AUTH", WMI_TLV_PEER_AUTH); c("PEER_FLAG_QOS", WMI_TLV_PEER_QOS); c("PEER_FLAG_NEED_PTK", WMI_TLV_PEER_NEED_PTK_4_WAY); c("PEER_FLAG_HT", WMI_TLV_PEER_HT);
	c("CIPHER_AES_CCM", WMI_TLV_CIPHER_AES_CCM); c("CIPHER_NONE", WMI_TLV_CIPHER_NONE);
	c("SVC_RX_FULL_REORDER", WMI_TLV_SERVICE_RX_FULL_REORDER); c("SVC_MGMT_TX_WMI", WMI_TLV_SERVICE_MGMT_TX_WMI);
	c("SVC_EXTEND_ADDRESS", WMI_TLV_SERVICE_SUPPORT_EXTEND_ADDRESS); 
	c("FLAG_MGMT_BUNDLE_TX_COMPL", WMI_TLV_FLAG_MGMT_BUNDLE_TX_COMPL);

	// ── INIT com 1 bloco de memoria do host ──
	{ struct wmi_tlv_init_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_INIT_CMD, sizeof *cmd);
	  struct wmi_tlv_resource_config *cfg = put_tlv(WMI_TLV_TAG_STRUCT_RESOURCE_CONFIG, sizeof *cfg);
	  struct host_memory_chunk_tlv *chunk; size_t chunks_len = 1 * (sizeof(*chunk) + sizeof(struct wmi_tlv));
	  u8 *chunks = put_tlv(WMI_TLV_TAG_ARRAY_STRUCT, chunks_len);
	  cmd->abi.abi_ver0 = WMI_TLV_ABI_VER0; cmd->abi.abi_ver1 = WMI_TLV_ABI_VER1; cmd->abi.abi_ver_ns0 = WMI_TLV_ABI_VER_NS0;
	  cmd->abi.abi_ver_ns1 = WMI_TLV_ABI_VER_NS1; cmd->abi.abi_ver_ns2 = WMI_TLV_ABI_VER_NS2; cmd->abi.abi_ver_ns3 = WMI_TLV_ABI_VER_NS3;
	  cmd->num_host_mem_chunks = 1;
	  cfg->num_vdevs = 4; cfg->num_peers = 33; cfg->ast_skid_limit = 0x10; cfg->num_wds_entries = 0x20;
	  cfg->num_offload_peers = 0; cfg->num_offload_reorder_bufs = 0; cfg->num_peer_keys = 2; cfg->num_tids = 66;
	  cfg->tx_chain_mask = 7; cfg->rx_chain_mask = 7; cfg->rx_timeout_pri[0] = 0x64; cfg->rx_timeout_pri[1] = 0x64; cfg->rx_timeout_pri[2] = 0x64; cfg->rx_timeout_pri[3] = 0x28;
	  cfg->rx_decap_mode = 1; cfg->scan_max_pending_reqs = 4; cfg->bmiss_offload_max_vdev = 4; cfg->roam_offload_max_vdev = 4; cfg->roam_offload_max_ap_profiles = 8;
	  cfg->tx_dbg_log_size = 0x400; cfg->gtk_offload_max_vdev = 2; cfg->num_msdu_desc = 1056; cfg->max_frag_entries = 2; cfg->num_tdls_vdevs = 1;
	  cfg->num_tdls_conn_table_entries = 0x20; cfg->beacon_tx_offload_max_vdev = 2; cfg->num_multicast_filter_entries = 5; cfg->num_wow_filters = 22;
	  cfg->num_keep_alive_pattern = 6; cfg->max_tdls_concurrent_sleep_sta = 1; cfg->max_tdls_concurrent_buffer_sta = 1; cfg->host_capab = WMI_TLV_FLAG_MGMT_BUNDLE_TX_COMPL;
	  struct wmi_tlv *t = (void*)chunks; t->tag = WMI_TLV_TAG_STRUCT_WLAN_HOST_MEMORY_CHUNK; t->len = sizeof(*chunk); chunk = (void*)t->value;
	  chunk->ptr = 0x12340000; chunk->size = 0x8000; chunk->req_id = 3;
	  dump("INIT_ONE_CHUNK"); }
	// ── START_SCAN: 3 canais, 1 SSID curinga, broadcast BSSID, 8 bytes de IE ──
	{ struct wmi_tlv_start_scan_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_START_SCAN_CMD, sizeof *cmd);
	  u32 sid = WMI_HOST_SCAN_REQ_ID_PREFIX | 0, rid = WMI_HOST_SCAN_REQUESTOR_ID_PREFIX | 1;
	  cmd->common.scan_id = sid; cmd->common.scan_req_id = rid; cmd->common.vdev_id = 0; cmd->common.scan_priority = WMI_SCAN_PRIORITY_LOW;
	  cmd->common.notify_scan_events = WMI_SCAN_EVENT_STARTED | WMI_SCAN_EVENT_COMPLETED | WMI_SCAN_EVENT_BSS_CHANNEL | WMI_SCAN_EVENT_FOREIGN_CHANNEL | WMI_SCAN_EVENT_FOREIGN_CHANNEL_EXIT | WMI_SCAN_EVENT_DEQUEUED;
	  cmd->common.dwell_time_active = 50; cmd->common.dwell_time_passive = 150; cmd->common.min_rest_time = 50; cmd->common.max_rest_time = 500;
	  cmd->common.max_scan_time = 20000; cmd->common.probe_delay = 5; cmd->common.scan_ctrl_flags = WMI_SCAN_CHAN_STAT_EVENT;
	  cmd->burst_duration_ms = 0; cmd->num_channels = 3; cmd->num_ssids = 1; cmd->num_bssids = 1; cmd->ie_len = 8; cmd->num_probes = 3;
	  cmd->common.scan_ctrl_flags ^= WMI_SCAN_FILTER_PROBE_REQ;
	  u32 *ch = put_tlv(WMI_TLV_TAG_ARRAY_UINT32, 3 * 4); ch[0] = 2412; ch[1] = 2437; ch[2] = 5180;
	  struct wmi_ssid *ss = put_tlv(WMI_TLV_TAG_ARRAY_FIXED_STRUCT, sizeof(struct wmi_ssid)); ss[0].ssid_len = 0;
	  struct wmi_mac_addr *bs = put_tlv(WMI_TLV_TAG_ARRAY_FIXED_STRUCT, sizeof(struct wmi_mac_addr)); memset(bs[0].addr, 0xff, 6);
	  u8 *ie = put_tlv(WMI_TLV_TAG_ARRAY_BYTE, 8); u8 ies[8] = {1, 4, 0x02, 0x04, 0x0b, 0x16, 0xdd, 0}; memcpy(ie, ies, 8);
	  dump("START_SCAN_3CH"); }
	{ struct wmi_stop_scan_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_STOP_SCAN_CMD, sizeof *cmd);
	  cmd->req_type = WMI_SCAN_STOP_ONE; cmd->vdev_id = 0; cmd->scan_id = WMI_HOST_SCAN_REQ_ID_PREFIX | 0; cmd->scan_req_id = WMI_HOST_SCAN_REQUESTOR_ID_PREFIX | 1;
	  dump("STOP_SCAN"); }
	// ── SCAN_CHAN_LIST: canal 1 (ativo) e canal 52 (DFS, passivo) ──
	{ struct wmi_tlv_scan_chan_list_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_SCAN_CHAN_LIST_CMD, sizeof *cmd); cmd->num_scan_chans = 2;
	  size_t clen = 2 * (sizeof(struct wmi_tlv) + sizeof(struct wmi_channel)); u8 *chans = put_tlv(WMI_TLV_TAG_ARRAY_STRUCT, clen);
	  for (int i = 0; i < 2; i++) { struct wmi_tlv *t = (void*)(chans + i * (sizeof(struct wmi_tlv) + sizeof(struct wmi_channel))); t->tag = WMI_TLV_TAG_STRUCT_CHANNEL; t->len = sizeof(struct wmi_channel);
	    if (i == 0) put_channel((void*)t->value, 2412, MODE_11G, 0, 0, 40, 40); else put_channel((void*)t->value, 5260, MODE_11A, 1, 1, 46, 46); }
	  dump("SCAN_CHAN_LIST_2"); }
	{ struct wmi_vdev_create_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_CREATE_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->vdev_type = WMI_VDEV_TYPE_STA; cmd->vdev_subtype = 0; memcpy(cmd->vdev_macaddr.addr, MAC, 6); dump("VDEV_CREATE_STA"); }
	{ struct wmi_vdev_delete_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_DELETE_CMD, sizeof *cmd); cmd->vdev_id = 0; dump("VDEV_DELETE"); }
	{ struct wmi_tlv_vdev_start_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_START_REQUEST_CMD, sizeof *cmd);
	  cmd->vdev_id = 0; cmd->bcn_intval = 100; cmd->dtim_period = 1; cmd->flags = 0;
	  struct wmi_channel *ch = put_tlv(WMI_TLV_TAG_STRUCT_CHANNEL, sizeof *ch); memset(ch, 0, sizeof *ch);
	  ch->mhz = 2437; ch->band_center_freq1 = 2437; ch->min_power = 0; ch->max_power = 40; ch->reg_power = 40; ch->max_tx_power = 40; ch->mode = MODE_11NG_HT20;
	  put_tlv(WMI_TLV_TAG_ARRAY_STRUCT, 0); dump("VDEV_START_CH6_HT20"); }
	{ struct wmi_vdev_up_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_UP_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->vdev_assoc_id = 5; memcpy(cmd->vdev_bssid.addr, BSS, 6); dump("VDEV_UP"); }
	{ struct wmi_vdev_down_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_DOWN_CMD, sizeof *cmd); cmd->vdev_id = 0; dump("VDEV_DOWN"); }
	{ struct wmi_vdev_stop_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_STOP_CMD, sizeof *cmd); cmd->vdev_id = 0; dump("VDEV_STOP"); }
	{ struct wmi_vdev_set_param_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_SET_PARAM_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->param_id = 0x1234; cmd->param_value = 7; dump("VDEV_SET_PARAM"); }
	{ struct wmi_vdev_install_key_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_INSTALL_KEY_CMD, sizeof *cmd);
	  cmd->vdev_id = 0; cmd->key_idx = 0; cmd->key_flags = WMI_KEY_PAIRWISE; cmd->key_cipher = WMI_TLV_CIPHER_AES_CCM; cmd->key_len = 16; memcpy(cmd->peer_macaddr.addr, BSS, 6);
	  u8 *k = put_tlv(WMI_TLV_TAG_ARRAY_BYTE, 16); for (int i = 0; i < 16; i++) k[i] = 0x10 + i; dump("INSTALL_KEY_PTK"); }
	{ struct wmi_tlv_peer_create_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_PEER_CREATE_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->peer_type = WMI_PEER_TYPE_DEFAULT; memcpy(cmd->peer_addr.addr, BSS, 6); dump("PEER_CREATE"); }
	{ struct wmi_peer_delete_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_PEER_DELETE_CMD, sizeof *cmd); cmd->vdev_id = 0; memcpy(cmd->peer_macaddr.addr, BSS, 6); dump("PEER_DELETE"); }
	{ struct wmi_peer_set_param_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_PEER_SET_PARAM_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->param_id = WMI_TLV_PEER_AUTHORIZE; cmd->param_value = 1; memcpy(cmd->peer_macaddr.addr, BSS, 6); dump("PEER_AUTHORIZE"); }
	{ struct wmi_tlv_peer_assoc_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_PEER_ASSOC_COMPLETE_CMD, sizeof *cmd);
	  cmd->vdev_id = 0; cmd->new_assoc = 1; cmd->assoc_id = 5; cmd->flags = WMI_TLV_PEER_AUTH | WMI_TLV_PEER_NEED_PTK_4_WAY | WMI_TLV_PEER_HT; cmd->caps = 0x0431;
	  cmd->listen_intval = 1; cmd->ht_caps = 0x01ad; cmd->max_mpdu = 65535; cmd->mpdu_density = 4; cmd->rate_caps = WMI_RC_HT_FLAG | WMI_RC_DS_FLAG; cmd->nss = 2;
	  cmd->vht_caps = 0; cmd->phy_mode = MODE_11NG_HT20; cmd->num_legacy_rates = 5; cmd->num_ht_rates = 16; memcpy(cmd->mac_addr.addr, BSS, 6);
	  u8 *lr = put_tlv(WMI_TLV_TAG_ARRAY_BYTE, 8); u8 l[5] = {0x82, 0x84, 0x8b, 0x96, 12}; memcpy(lr, l, 5);
	  u8 *hr = put_tlv(WMI_TLV_TAG_ARRAY_BYTE, 16); for (int i = 0; i < 16; i++) hr[i] = i;
	  struct wmi_vht_rate_set *v = put_tlv(WMI_TLV_TAG_STRUCT_VHT_RATE_SET, sizeof *v); (void)v; dump("PEER_ASSOC_HT"); }
	{ struct wmi_tlv_pdev_set_param_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_PDEV_SET_PARAM_CMD, sizeof *cmd); cmd->param_id = 0x55; cmd->param_value = 1; dump("PDEV_SET_PARAM"); }
	{ struct wmi_sta_powersave_param_cmd *cmd = put_tlv(WMI_TLV_TAG_STRUCT_STA_POWERSAVE_PARAM_CMD, sizeof *cmd); cmd->vdev_id = 0; cmd->param_id = WMI_STA_PS_PARAM_RX_WAKE_POLICY; cmd->param_value = WMI_STA_PS_RX_WAKE_POLICY_WAKE; dump("STA_PS_RX_WAKE"); }
	// ── eventos sinteticos (para testar os decodificadores) ──
	{ struct wmi_tlv_svc_rdy_ev *ev = put_tlv(WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT, sizeof *ev);
	  ev->fw_build_vers = 0x309; ev->abi.abi_ver0 = WMI_TLV_ABI_VER0; ev->abi.abi_ver_ns0 = WMI_TLV_ABI_VER_NS0; ev->abi.abi_ver_ns1 = WMI_TLV_ABI_VER_NS1;
	  ev->abi.abi_ver_ns2 = WMI_TLV_ABI_VER_NS2; ev->abi.abi_ver_ns3 = WMI_TLV_ABI_VER_NS3; ev->ht_cap_info = 0x1ad; ev->num_rf_chains = 2; ev->num_mem_reqs = 1;
	  struct hal_reg_capabilities *r = put_tlv(WMI_TLV_TAG_STRUCT_HAL_REG_CAPABILITIES, sizeof *r); r->eeprom_rd = 0x6c;
	  u32 *bm = put_tlv(WMI_TLV_TAG_ARRAY_UINT32, 16); bm[0] = 1u << 3; bm[WMI_TLV_SERVICE_RX_FULL_REORDER / 32] |= 1u << (WMI_TLV_SERVICE_RX_FULL_REORDER % 32);
	  size_t ml = sizeof(struct wmi_tlv) + sizeof(struct wlan_host_mem_req); u8 *mr = put_tlv(WMI_TLV_TAG_ARRAY_STRUCT, ml);
	  struct wmi_tlv *t = (void*)mr; t->tag = WMI_TLV_TAG_STRUCT_WLAN_HOST_MEM_REQ; t->len = sizeof(struct wlan_host_mem_req);
	  struct wlan_host_mem_req *q = (void*)t->value; q->req_id = 3; q->unit_size = 256; q->num_unit_info = NUM_UNITS_IS_NUM_PEERS; q->num_units = 0;
	  dump("EV_SVC_RDY_SAMPLE"); }
	{ struct wmi_tlv_rdy_ev *ev = put_tlv(WMI_TLV_TAG_STRUCT_READY_EVENT, sizeof *ev); ev->status = 0; memcpy(ev->mac_addr.addr, MAC, 6); dump("EV_READY_SAMPLE"); }
	{ struct wmi_tlv_mgmt_rx_ev *ev = put_tlv(WMI_TLV_TAG_STRUCT_MGMT_RX_HDR, sizeof *ev); ev->channel = 6; ev->snr = 40; ev->buf_len = 6; ev->status = 0;
	  u8 *f = put_tlv(WMI_TLV_TAG_ARRAY_BYTE, 8); memcpy(f, "\x80\x00\x00\x00\xff\xff", 6); dump("EV_MGMT_RX_SAMPLE"); }
	{ struct wmi_scan_event *ev = put_tlv(WMI_TLV_TAG_STRUCT_SCAN_EVENT, sizeof *ev); ev->event_type = WMI_SCAN_EVENT_COMPLETED; ev->reason = 0; ev->channel_freq = 2412; ev->vdev_id = 0; dump("EV_SCAN_DONE_SAMPLE"); }
	{ struct wmi_vdev_start_response_event *ev = put_tlv(WMI_TLV_TAG_STRUCT_VDEV_START_RESPONSE_EVENT, sizeof *ev); ev->vdev_id = 0; ev->status = 0; dump("EV_VDEV_START_SAMPLE"); }
	return 0;
}
