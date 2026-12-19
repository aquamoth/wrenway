var cliFile = {
        show:[
            {id: 'showVersion'},
            {id: 'showUsersCurrent'},
            {id: 'showWlanHalStaInfo'},
        // country code
            {id: 'showCountryCodeList'},
            {id: 'showDefaultCountryCode'},
            {id: 'showWlanDefaultCountryCode'},
        // Uplink
            {id: 'showAPMgnt'},
        // TimeZone
            {id: 'showClockStatus'},
            {id: 'showClockTime'},
            {id: 'showClockTimeZone'},
            {id: 'showClockDate'},
        // Radio
            {id: 'showWlanChannelA'},
            {id: 'showWlanChannelG'},
            {id: 'showWlanChannel6g'},
            {id: 'showWlanRadioProfAll'},
            {id: 'showWlanRadioProf', needArg: true, argv: [['all']]},
            {id: 'showWlan2All'},
        // SSID
            {id: 'showWlanSSIDProfAll'},
            {id: 'showWlanSECProfAll'},
        // Change Password
            {id: 'showUserdata', needArg: true, argv: [['admin']]},
            {id: 'showWizStatus'}, /* status :
                                    *	(1) default : the radio, ssid, security profile is default setting
                                    *   (2) notDefault : the radio, ssid, security profile has been setting but not through wizard
                                    *	(3) hasWizProfile : user use wizard to setting.
                                    */
        // only admin can use Wizard
            {id: 'showUsersCurrent'},
            {id:'showPwMinlength'},
            {id:'showPwComplexityVerifyStatus'}
        ]
    };

    var wiz_Btn = new Ext.Toolbar({
        id: 'wiz_Btn',
        items: [
            {
                text: 'Back',//mplang['_Prev'],
                id: 'wiz_prev',
                style: 'background-color: #e6e6e6;margin-right: 4px;',
                hidden: true,
                handler: function() {
                    navigate("prev");
                }
            },
            {
                text: mplang['_Next'],
                id: 'wiz_next',
                cls: 'wiz_btnEnable',
                handler: function() {
                    navigate("next");
                }
            },
            {
                text: mplang['_Save'],
                id: 'wiz_save',
                formBind: true,
                hidden: true,
                handler: function() {
                    cfgCLI();
                }
            },
            {
                text: (wiz_caller == 'dashboard')?mplang['_Cancel']:'Exit',
                id: 'wiz_cancel',
                handler: function() {
                    if(wiz_caller == 'dashboard'){
                        Ext.getCmp('initwizwin').removeAll();
                        Ext.getCmp('initwizwin').close();
                    }else{
                        wiz_caller = 'wizFromDefaultSet';
                        igr_unload = true;
                        var applyCmds=['netconf inactivate','manager ap ac-discovery disable','no tri-mode activate']; //remove next step
                        Ext.getBody().mask('Loading...', 'x-mask-loading');
                        Ext.Ajax.request({
                            url: '/cgi-bin/zysh-cgi',
                            method: 'POST',
                            params: {
                                filter: 'js2',
                                cmd: composeCLI(applyCmds),
                                write:1
                            },
                            callback: function(options, success, response) {
                                if(success){
                                    top.location.href = "../../web-pages/index/index.html?dt=" + new Date().getTime();
                                }
                            }
                        });
                    }
                    from_wizard = false;
                }
            }
        ]
    });
