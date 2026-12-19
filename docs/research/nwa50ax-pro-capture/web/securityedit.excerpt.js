var dot1xField = new Ext.zyFieldSetPanel({
            id:'dot1xField',
            items:[{
                xtype: 'zycheckbox',
                boxLabel: 'Enterprise',
                id:'1x_checkbox',
                hidden:(!ZLDSYSPARM_GUI_NOT_SUPPORT_8021X)? !((rec.get('_Security')=='none')||(rec.get('_Security')=='wep')) || (rec.get('_Security')=='enhanced-open'):true,
                checked: ((rec.get('_EAP_auth')=='yes')||(rec.get('_EAP_auth')==true)),
                previousValue: ((rec.get('_EAP_auth')=='yes')||(rec.get('_EAP_auth')==true)),
            {
                xtype: 'zyradio',
                hideLabel: true,
                boxLabel: 'Enterprise',
                id:'1x_radio',
                hidden:(!ZLDSYSPARM_GUI_NOT_SUPPORT_8021X)? ((rec.get('_Security')=='none')||(rec.get('_Security')=='wep')) || (rec.get('_Security')=='enhanced-open'):true,
                name: 'authmode',
                checked: ((rec.get('_EAP_auth')=='yes')||(rec.get('_EAP_auth')==true)),
                previousValue: ((rec.get('_EAP_auth')=='yes')||(rec.get('_EAP_auth')==true)),
