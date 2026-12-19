{
                    xtype:'zycombo',
                    store : [['localbridge', 'Local Bridge'], ['nat', 'NAT']],
                    fieldLabel:'Forwarding Mode',
                    id:'ssid_forward',
                    allowBlank: false,
                    value: rec.get('_Forward_mode'),
                    previousValue: rec.get('_Forward_mode'),
                    listeners: {
                        select: function(combo) {
                            if(combo.value=='nat'){
                                setDisable(['introbss'], false);
                                setHide(['l2prof','vlanid']);
                            }else{
                                setShow(['l2prof','vlanid']);
                                if (rec.get('_L2Isolation_profile')!='disable'&&rec.get('_L2Isolation_profile')!=''){
                                    setDisable(['introbss'], true);
                                    Ext.getCmp('introbss').setValue(true);
                                }else{
                                    setDisable(['introbss'], false);
                                }
                            }
                            handleFn(rec, '_Forward_mode', combo.getValue(), combo.previousValue);
                        }
                    }
                },
                {
                    xtype:(/^(Wiz_SSID_.)$/.test(rec.get('__name'))) ? 'zysuffixtextfield' : 'zysuffixcombo' ,
                    id: 'secprof',
                    valueField: '_Name',
                    displayField: '_Name',
                    store : securitySS,
                    fieldLabel:_T('_ssidedit','_Sec_Profile'),
                    value: rec.get('_Security_profile'),
                    previousValue: rec.get('_Security_profile'),
                    readOnly: (/^(Wiz_SSID_.)$/.test(rec.get('__name'))),
                    cls: (/^(Wiz_SSID_.)$/.test(rec.get('__name')))?'show-value':'',
                    listeners: {
                        select: function(combo) {
                            if(showWizStatus.getAt(0).get('_status') == 'hasWizProfile')
                {
                    xtype: 'zysuffixnumberfield',
                    id: 'vlanid',
                    itemCls: DATA_FORWARD_SRV_SUPPORT? 't-indent-l1' : '',
                    hidden: (rec.get('_Forward_mode')=='tunnel'||rec.get('_Forward_mode')=='nat'),
                    fieldLabel: _T('_ssidedit','_VLAN_ID'),
                    suffix: '(1~4094)',
                    minValue: 1,
                    maxValue: 4094,
                    allowBlank: false,
                    value: rec.get('_SSID_VLAN_id'),
                    previousValue: rec.get('_SSID_VLAN_id'),
                    listeners: {
                        change: function(e) {
                            handleFn(rec, '_SSID_VLAN_id', e.getValue(), e.previousValue);
                        }
                    }
                },
