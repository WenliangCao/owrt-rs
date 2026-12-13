/* In-memory oracle for check_ubusd_acl.py. Use upstream's actual static
 * loader and private-query serializer. Never open a socket or call NSS. */
#define getpwnam fixture_user
#define getgrnam fixture_group
#include "ubus/ubusd_acl.c"

#include <assert.h>
#include <stdio.h>

struct blob_buf b;

struct passwd *fixture_user(const char *name)
{
	static struct passwd user;
	assert(!strcmp(name, "network") || !strcmp(name, "dnsmasq"));
	user.pw_uid = !strcmp(name, "dnsmasq") ? 453 : 101;
	return &user;
}

struct group *fixture_group(const char *name)
{
	static struct group group = { .gr_gid = 42 };
	assert(!strcmp(name, "staff"));
	return &group;
}

static void query(const char *path)
{
	int extra[] = { 42 };
	struct ubus_client clients[] = {
		{ .uid = 453, .gid = 453 }, { .uid = 101, .gid = 101 },
		{ .uid = 102, .gid = 42 },
		{ .uid = 103, .gid = 99, .n_extra_gid = 1, .extra_gid = extra },
		{ .uid = 104, .gid = 104 }
	};
	const char *methods[] = { "call", "status", "list", "report" };
	for (size_t i = 0; i < ARRAY_SIZE(clients); i++) {
		for (int op = UBUS_ACL_PUBLISH; op <= UBUS_ACL_SEND; op++) {
			size_t count = op == UBUS_ACL_ACCESS ? ARRAY_SIZE(methods) : 1;
			for (size_t k = 0; k < count; k++)
				putchar(ubusd_acl_check(&clients[i], path, methods[k], op) ? '0' : '1');
		}
	}

	putchar(' ');
	blob_buf_init(&b, 0);
	struct ubus_object obj = { .path.key = path };
	ubusd_reply_add(&obj);
	const unsigned char *data = blob_data(b.head);
	for (size_t j = 0; j < blob_len(b.head); j++)
		printf("%02x", data[j]);
	putchar('\n');
	blob_buf_free(&b);
}

int main(void)
{
	/* The largest fixture is four pairs of documents. Keep the backing
	 * blobs alive until all rows referring to their fields are removed. */
	struct ubusd_acl_file *files[8];
	struct blob_buf buffers[ARRAY_SIZE(files)] = {};
	size_t n = 0;
	char *line = NULL;
	size_t size = 0;

	ubus_init_string_tree(&ubusd_acls, true);
	while (getline(&line, &size, stdin) >= 0 && line[0] != '\n') {
		assert(n < ARRAY_SIZE(files));
		blob_buf_init(&buffers[n], 0);
		if (!blobmsg_add_json_from_string(&buffers[n], line))
			return 2;
		struct ubusd_acl_file *file = calloc(1, sizeof(*file));
		assert(file);
		INIT_LIST_HEAD(&file->acl);
		file->blob = buffers[n].head;
		ubusd_acl_file_add(file);
		files[n++] = file;
	}
	assert(n);
	while (getline(&line, &size, stdin) >= 0) {
		line[strcspn(line, "\n")] = 0;
		query(line);
	}
	free(line);
	while (n) {
		n--;
		ubusd_acl_file_free(files[n]);
		blob_buf_free(&buffers[n]);
	}
	return ferror(stdin) || ferror(stdout);
}
