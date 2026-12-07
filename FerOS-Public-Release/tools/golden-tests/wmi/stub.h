#include <stdio.h>
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
typedef uint8_t u8; typedef uint16_t u16; typedef uint32_t u32; typedef uint64_t u64; typedef int8_t s8; typedef int16_t s16; typedef int32_t s32;
typedef uint16_t __le16; typedef uint32_t __le32; typedef uint64_t __le64; typedef uint16_t __be16; typedef uint32_t __be32;
#define __packed __attribute__((packed))
#define BIT(x) (1u<<(x))
#define BIT_ULL(x) (1ull<<(x))
#define GENMASK(h,l) (((~0u) << (l)) & (~0u >> (31 - (h))))
#define ETH_ALEN 6
#define IEEE80211_MAX_SSID_LEN 32
#define DECLARE_BITMAP(n,b) unsigned long n[((b)+63)/64]
#define __aligned(x) __attribute__((aligned(x)))
#define WLAN_MAX_KEY_LEN 32
#define NL80211_NUM_BANDS 3
#define IEEE80211_NUM_ACS 4
#define IEEE80211_MAX_DATA_LEN 2304
#define BITS_PER_LONG 64
#define BUILD_BUG_ON(x)
#define ARRAY_SIZE(a) (sizeof(a)/sizeof((a)[0]))
#define __bitwise
#define static_assert(...)
struct ath10k; struct sk_buff; struct ieee80211_channel; struct cfg80211_chan_def; struct ieee80211_tx_queue_params; struct ath10k_vif;
enum nl80211_band { NL80211_BAND_2GHZ, NL80211_BAND_5GHZ, NL80211_BAND_60GHZ };
enum nl80211_channel_type {X};
typedef int32_t __s32; typedef uint64_t dma_addr_t;
#define __force
#define cpu_to_le32(x) (x)
#define le32_to_cpu(x) (x)
#define __cpu_to_le32(x) (x)
#define __le32_to_cpu(x) (x)
#define DECLARE_FLEX_ARRAY(t,n) t n[0]
