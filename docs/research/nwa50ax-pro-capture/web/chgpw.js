/*
 * ZyXEL Library 1.0
 * 05/25/2009
 * Copyright(c) 2008-2010, ZyXEL cop.
 * http://example.com
 */
Ext.namespace('zy');
zy.chgpw = function() {
    var isEnterpriseWlan = (typeof ZLDSYSPARM_PRODUCT_LINE == "undefined") ? false : (typeof ZLD_PRODUCT_LINE_ENTERPRISE_WLAN == "undefined") ? false :(ZLDSYSPARM_PRODUCT_LINE == ZLD_PRODUCT_LINE_ENTERPRISE_WLAN);
    var CUSTOMIZE_PAGE_SUPPORT = typeof ZLDCONFIG_CUSTOMIZED_LOGIN_PAGE == "undefined" ? false : ZLDCONFIG_CUSTOMIZED_LOGIN_PAGE;
    var WEBLOGIN_WIZARD_SUPPORT = typeof ZLDCONFIG_WEBLOGIN_WIZARD == "undefined" ? false : ZLDCONFIG_WEBLOGIN_WIZARD;
    var cgpwForm, loginTitle;
    /* private variables */
    var cliFile = {
        /* show command */
        show:[{id: 'showChgPw', needArg: true, argv: []}],
        showLogin:[{id:'showVersion'},{id:'showPwMinlength'},{id:'showPwComplexityVerifyStatus'}]
    };
    var showCmd = cliFile.show; /* point to show */
    var showTitle = cliFile.showLogin;
    if(CUSTOMIZE_PAGE_SUPPORT)
        showTitle.push({id:'showPageCustom'}, {id:'showLogindeftitle'},{id:'showLoginPageSet'});

    var igr_unload = false;
    var keymap = function() {
        var map = new Ext.KeyMap(Ext.getDoc(), [{
            key: Ext.EventObject.F5,
            ctrl: false,
            fn: function(keycode, e){
                igr_unload = true;
            }
        },{
            key: Ext.EventObject.F5,
            ctrl: true,
            fn: function(keycode, e){
                igr_unload = false;
            }
        }]);
    }
    /* private function */
    var renderPage = function(){
        cgpwForm = new Ext.zyFormPanel({
            id:'confirmpw',
            labelWidth: 100,
            renderTo: 'confirm',
            baseCls: 'x-login',
            border:false,
            listeners: {
                afterlayout: function(){
                    Ext.getCmp('newpd').focus();
                    Ext.getCmp('newpd').validate();
                }
            },
            items: [
                {
                    xtype:'panel',
                    border:false
                },
                {
                    xtype: 'zysuffixtextfield',
                    hideLabel: true,
                    inputType: 'password',
                    suffix: '<div id="chpwdeyeicon" onclick="chgpasswordeye()" style="width:24px;height:24px;display:inline;margin-left:25px;cursor: pointer"><img src="./images/password_hide.png"></div>',
                    id:'newpd',
                    width:155,
                    height: 30,
                    name:'newpassword',
                    complexity: 'no',
                    allowBlank: false,
                    minLength: 4,
                    maxLength: 63,
                    vtype: 'chkDefPasswd',
                    listeners: {
                        keyup: function(e) {
                            Ext.getCmp('retype').allowBlank = Ext.isEmpty(e.getValue());
                            Ext.getCmp('retype').validate();
                        }
                    }
                },
                {
                    xtype:'zysuffixtextfield',
                    suffix: '<div id="rechpwdeyeicon" onclick="rechgpasswordeye()" style="width:24px;height:24px;display:inline;margin-left:25px;cursor: pointer"><img src="./images/password_hide.png"></div>',
                    hideLabel: true,
                    inputType: 'password',
                    id:'retype',
                    width:155,
                    height: 30,
                    name:'retypepassword',
                    allowBlank: true,
                    minLength: 4,
                    maxLength: 63,
                    confirmTo: 'newpd',
                    vtype: 'passwdmatch'
                },
                {
                    xtype: 'textfield',
                    id:'_perform',
                    hidden: true,
                    name: 'perform',
                    value : ''
                }
            ],
            buttonAlign:'center',
            buttons: [
                {
                    text: mplang['_Apply'],
                    style : 'margin-top:72px;',
                    formBind: true,
                    handler: function(){
                        /*change password Configure CLI */
                        var applyCmds ='';
                        if(new URLSearchParams(window.location.search).get('from')=='wiz'){
                            applyCmds=['username admin password ' + Ext.getCmp('newpd').getValue() + ' user-type admin', 'tri-mode activate'];
                        }else{
                            applyCmds=['username admin password ' + Ext.getCmp('newpd').getValue() + ' user-type admin'];
                        }
                        Ext.Ajax.request({
                            url: zyCGI_P,
                            method: 'POST',
                            params: { filter:'js2', cmd:composeCLI(applyCmds), write:1 }
                        });
                        retrieveData('zy.chgpw', showTitle, 'callback');
                    }
                },
                {
                    text: mplang['_Reset'],
                    style : 'margin-top:72px;',
                    id:'_reset',
                    handler: function() {
                        Ext.getCmp('newpd').setValue('');
                        Ext.getCmp('retype').setValue('');
                        Ext.getCmp('retype').allowBlank = true;
                        Ext.getCmp('retype').validate();
                    }
                }
            ]
        });
    }
    return {
        init: function() {
            retrieveData('zy.chgpw', showTitle, 'emptycb');
            keymap();
            renderPage();
        },
        emptycb: function(){
            top.document.title = showVersion.getAt(0).get('_model');
            Ext.getCmp('newpd').minLength = parseInt(showPwMinlength.getAt(0).get('_password_minimum_length'));
            Ext.getCmp('newpd').complexity = showPwComplexityVerifyStatus.getAt(0).get('_password_complexity_verify_status');
            if(CUSTOMIZE_PAGE_SUPPORT){
                if(showPageCustom.getAt(0).get('_Page_mode') == 'default'){
                    loginTitle = showLogindeftitle.getAt(0).get('_Default_title');
                }else{
                    loginTitle = showLoginPageSet.getAt(0).get('_login_title');
                }
            }else{
                loginTitle = showVersion.getAt(0).get('_model');
            }
        },
        getLoginTitle: function(){
            return loginTitle;
        },
        callback: function(){
            if(cgpwForm.getForm().isValid()){
                Ext.getBody().mask("Password validation...", 'x-mask-loading');
                Ext.Ajax.request({
                    url: '/setuser.cgi?perform=logout',
                    method: 'GET',
                    success: function(response,options){
                        top.location.href='/';
                    },
                    failure: function(response,options){
                        Ext.getBody().unmask();
                    }
                });
            }
        },
        ignore_unload: function(){
            return igr_unload;
        }
    };
}();
Ext.onReady(zy.chgpw.init, zy.chgpw, true);
