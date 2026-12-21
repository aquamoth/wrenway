// SPDX-License-Identifier: GPL-2.0-only
// The generic ECAM PCIe host, which a kernel builds in, as one module: drivers/pci/ecam.c and
// drivers/pci/controller/pci-host-common.c and pci-host-generic.c. Modules can't use ecam.c's
// request_resource_conflict(); request_resource() tells only that there was a conflict, which is
// all ecam.c needs but for its message.
#include <linux/ioport.h>
#include <linux/module.h>

static struct resource *lab_request_resource_conflict(struct resource *root, struct resource *new)
{
	return request_resource(root, new) ? root : NULL;
}
#define request_resource_conflict lab_request_resource_conflict

#include "ecam.c"
#include "pci-host-common.c"
#include "pci-host-generic.c"
