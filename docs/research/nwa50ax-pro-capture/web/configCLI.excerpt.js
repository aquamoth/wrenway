forwardmode: function(comp) {
        this.addCLI(String.format('data-forward {0} {1}', comp.mode, comp.mode == 'localbridge' ? '' :comp.iface));
    },
    vlanid: function(comp) {
        this.addCLI(String.format('{0} vlan-id {1}', comp.state.isNO ? this.params.NO : this.params.Empty, comp.id));
    },
    securityProf: function(secprof) {
        this.addCLI(String.format('security {0}', secprof));
    },

    setWPApsk: function(n) {
        this.addCLI(String.format('wpa-psk {0}', n));
    },
