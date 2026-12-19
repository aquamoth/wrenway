// SPDX-License-Identifier: GPL-2.0-only
// drivers/pci/ecam.c is built into a kernel that has a generic PCI host. Here it is a module.
#include <linux/ioport.h>
#include <linux/module.h>

// request_resource_conflict() isn't exported to modules. request_resource() is: it says only that
// the area is taken, not by what.
static struct resource *ecam_request_resource(struct resource *root, struct resource *new)
{
	static struct resource taken = { .name = "another resource" };

	return request_resource(root, new) ? &taken : NULL;
}
#define request_resource_conflict ecam_request_resource

#include "ecam.c"
MODULE_DESCRIPTION("PCI ECAM, as a module");
MODULE_LICENSE("GPL");
