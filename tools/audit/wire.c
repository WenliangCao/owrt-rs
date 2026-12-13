/* Offline good-input oracle. No daemon startup, syslog socket or kmsg. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "libubox/blobmsg.h"
#include "libubox/md5.h"
#include "ubox/log/syslog.c"

void ubus_notify_log(struct log_head *record) { (void)record; }
uint64_t udebug_timestamp(void) { abort(); }
void udebug_entry_init_ts(struct udebug_buf *b, uint64_t t) { abort(); }
void *udebug_entry_append(struct udebug_buf *b, const void *d, uint32_t n) { abort(); }
int udebug_entry_printf(struct udebug_buf *b, const char *s, ...) { abort(); }
void udebug_entry_add(struct udebug_buf *b) { abort(); }

static void digest(void)
{
	unsigned char input[65538], sum[16];
	const int extra[] = { 4095, 4096, 4097, 8191, 8192, 8193, 65535, 65536, 65537 };
	for (int i = 0; i < 65538; i++)
		input[i] = (i * 73) ^ (i >> 8);
	for (int i = 0; i < 1025 + ARRAY_SIZE(extra); i++) {
		int n = i <= 1024 ? i : extra[i - 1025];
		md5_ctx_t ctx;
		md5_begin(&ctx);
		md5_hash(input, n, &ctx);
		md5_end(sum, &ctx);
		fwrite(sum, 1, 16, stdout);
	}
}

static void blob(void)
{
	const int extra[] = { 63, 64, 65, 255, 256, 1024, 4096 };
	for (int n = 0; n <= 32; n++) {
		char key[33];
		memset(key, 'k', n);
		key[n] = 0;
		for (int i = 0; i < 33 + ARRAY_SIZE(extra); i++) {
			int len = i <= 32 ? i : extra[i - 33];
			char text[4102];
			memset(text, 'x', len);
			if (len) text[0] = (char)255;
			memcpy(text + len, "\0tail", 6);
			struct blob_buf b = {0};
			blob_buf_init(&b, 0);
			void *table = blobmsg_open_table(&b, key);
			blobmsg_add_u8(&b, "b", 1);
			blobmsg_add_field(&b, 0, "", "", 0);
			blobmsg_add_u16(&b, "i16", 0xfffa);
			blobmsg_add_u32(&b, "i32", 0x12345678);
			blobmsg_add_u64(&b, "i64", -256);
			blobmsg_add_u64(&b, "u64", UINT64_MAX);
			blobmsg_add_double(&b, "d", -3.25);
			void *array = blobmsg_open_array(&b, key);
			blobmsg_add_string(&b, "", text);
			blobmsg_add_field(&b, 0, "raw", text, len);
			blobmsg_close_array(&b, array);
			blobmsg_close_table(&b, table);
			fwrite(b.head, 1, blob_raw_len(b.head), stdout);
			blob_buf_free(&b);
		}
	}
}

static int history(int capacity, int lines, bool fixture)
{
	if (regcomp(&pat_prio, "^<([0-9]*)>(.*)", REG_EXTENDED) || log_buffer_init(capacity))
		return 2;
	const int sample[] = { 0, 1, 2, 7, 10, 99, 100, 101, 5000, -1, -5 };
	const int r83[] = { 0, 5 };
	const int *counts = fixture ? r83 : sample;
	const int ncounts = fixture ? ARRAY_SIZE(r83) : ARRAY_SIZE(sample);
	for (int i = 0; i < lines; i++) {
		char msg[1024];
		size_t n;
		if (fixture) {
			if (!fgets(msg, sizeof(msg), stdin)) return 4;
			n = strcspn(msg, "\n");
			if (msg[n] != '\n') return 5;
		} else {
			int len = i % 7 == 6 ? 200 : 60;
			n = sprintf(msg, "l%d_", i);
			memset(msg + n, 'x', len);
			n += len;
		}
		msg[n] = 0;
		log_add(msg, n + 1, 1);
		/* Large rings and R83: one final state, not quadratic output. */
		if ((fixture || capacity == 2097152) ? i + 1 != lines : (i > 10 && i % 5 != 4)) continue;
		for (int j = 0; j < ncounts; j++) {
			int count = counts[j], seen = 0;
			struct log_head *record = NULL;
			printf("%d %d", i, count);
			while ((record = log_list(count, record))) {
				if (!record->size) {
					printf(" SENTINEL");
					break;
				}
				if (++seen > lines) return 3;
				printf(" %u:%u:%s", record->id, record->size, record->data);
			}
			putchar('\n');
		}
	}
	regfree(&pat_prio);
	free(log);
	return 0;
}

/* Two policies from ubox/log/logd.c. Exercise the actual libubox parser. */
static const struct blobmsg_policy fields[] = {
	{ "lines", BLOBMSG_TYPE_INT32 }, { "stream", BLOBMSG_TYPE_BOOL },
	{ "oneshot", BLOBMSG_TYPE_BOOL }, { "event", BLOBMSG_TYPE_STRING }
};

static void put(struct blob_buf *b, int k, int pass)
{
	const char *name = fields[k].name;
	if (k == 0) blobmsg_add_u32(b, name, pass ? UINT32_MAX : 0);
	else if (k == 3) blobmsg_add_string(b, name, pass ? "second" : "first");
	else blobmsg_add_u8(b, name, k == 1 ? pass : !pass);
}

static int policy(const char *path)
{
	FILE *out = fopen(path, "wbx");
	if (!out) return 1;
	for (int i = 0; i < 1296; i++) {
		struct blob_buf b = {0};
		struct blob_attr *tb[4] = {0};
		blob_buf_init(&b, 0);
		blobmsg_add_u8(&b, "other", 1);
		int n = i;
		for (int k = 0; k < 4; k++, n /= 6) {
			int m = n % 6;
			if (m == 4 || m == 5) blobmsg_add_u16(&b, fields[k].name, 7);
			if (m == 1 || m == 2 || m == 4) put(&b, k, 0);
			if (m == 2 || m == 3) put(&b, k, 1);
			if (m == 3) put(&b, k, 0);
		}
		void *data = blob_data(b.head);
		uint32_t len = blob_len(b.head);
		if (blobmsg_parse(fields, 3, tb, data, len)) return 2;
		if (blobmsg_parse(fields + 3, 1, tb + 3, data, len)) return 3;
		printf("%d %d %d %d %s\n", i, tb[0] ? (int32_t)blobmsg_get_u32(tb[0]) : -100,
		       tb[1] ? blobmsg_get_bool(tb[1]) : 1, tb[2] ? blobmsg_get_bool(tb[2]) : 0,
		       tb[3] ? blobmsg_get_string(tb[3]) : "-");
		if (fwrite(&len, 4, 1, out) != 1 || fwrite(data, len, 1, out) != 1) return 4;
		blob_buf_free(&b);
	}
	return fclose(out) != 0;
}

int main(int argc, char **argv)
{
	if (argc == 2 && !strcmp(argv[1], "digest")) digest();
	else if (argc == 2 && !strcmp(argv[1], "blob")) blob();
	else if (argc == 4 && !strcmp(argv[1], "history")) return history(atoi(argv[2]), atoi(argv[3]), false);
	else if (argc == 2 && !strcmp(argv[1], "r83")) return history(4096, 320, true);
	else if (argc == 3 && !strcmp(argv[1], "policy")) return policy(argv[2]);
	else return 1;
	return fflush(stdout) != 0;
}
